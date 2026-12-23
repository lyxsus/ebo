//! Print a lowered function as a WebGPU compute shader that computes one row
//! per invocation. As with Metal, a row that meets anything out of the ordinary
//! raises its flag, and the virtual machine computes that row instead.
//!
//! The shader takes two words for each parameter of a row, the low one first,
//! and writes three words for a row: the result and the flag.
use super::{Function, Ir, Op, Refusal, Routine, Type, Unary};
use std::fmt::Write;

const PRELUDE: &str = include_str!("prelude.wgsl");
/// Invocations of one workgroup, the most that every WebGPU device allows.
pub const WORKGROUP: usize = 256;
/// Words of a row's answer.
pub const ANSWER: usize = 3;
/// WebGPU admits 127 levels of braces, and the printer adds a few of its own.
const MAX_NESTING: usize = 120;

fn name(ty: Type) -> &'static str {
    match ty {
        Type::Float32 => "u32",
        Type::Int => "vec2<u32>",
        Type::Bool => "bool",
        Type::Float64 => unreachable!("refused before printing"),
    }
}

fn whole(n: i64) -> String {
    let n = n as u64;
    format!("vec2<u32>({}u, {}u)", n as u32, n >> 32)
}

pub(super) fn emit(f: &Function) -> Result<String, String> {
    let fail = |reason: &str| Err(format!("cannot run {} on WebGPU: {reason}", f.name));
    if let Some(reason) = f.gpu_refusal() {
        return fail(match reason {
            Refusal::Float64 => "WGSL has no Float64. Use Float32",
            Refusal::WideConstant => "a constant needs more than 64 bits",
            Refusal::Transcendental => {
                "WebGPU's exp and log are only approximate, so their results would differ from the virtual machine"
            }
            Refusal::Power => "a floating power. Write the multiplications",
        });
    }
    let mut out = String::from(PRELUDE);
    let mut printer = Printer {
        function: f,
        text: String::new(),
        temporaries: 0,
        depth: 1,
        deepest: 0,
    };
    for (i, g) in f.globals.iter().enumerate() {
        printer.routine(g, &format!("g{i}() -> {}", name(g.result)));
    }
    for (i, r) in f.routines.iter().enumerate() {
        let parameters = r
            .parameters
            .iter()
            .enumerate()
            .map(|(i, ty)| format!("p{i}: {}", name(*ty)))
            .collect::<Vec<_>>();
        if parameters.len() > 255 {
            return fail("more than 255 parameters");
        }
        printer.routine(
            r,
            &format!("f{i}({}) -> {}", parameters.join(", "), name(r.result)),
        );
    }
    if printer.deepest > MAX_NESTING {
        return fail("choices are nested too deeply");
    }
    out.push_str(&printer.text);
    write!(
        out,
        "
@group(0) @binding(0) var<storage, read> input: array<u32>;
@group(0) @binding(1) var<storage, read_write> output: array<u32>;

@compute @workgroup_size({WORKGROUP})
fn ebo_rows(@builtin(global_invocation_id) id: vec3<u32>) {{
    let row = id.x;
    if (row >= arrayLength(&output) / {ANSWER}u) {{
        return;
    }}
"
    )
    .unwrap();
    let arity = f.parameters.len();
    for (i, (_, ty)) in f.parameters.iter().enumerate() {
        let low = format!("input[row * {}u + {}u]", 2 * arity, 2 * i);
        let high = format!("input[row * {}u + {}u]", 2 * arity, 2 * i + 1);
        let value = match ty {
            Type::Float32 => format!("checked({low})"),
            Type::Int => format!("vec2<u32>({low}, {high})"),
            Type::Bool => format!("{low} != 0u"),
            Type::Float64 => unreachable!("refused before printing"),
        };
        writeln!(out, "    let a{i} = {value};").unwrap();
    }
    let args = (0..arity).map(|i| format!("a{i}")).collect::<Vec<_>>();
    writeln!(out, "    let y = f{}({});", f.entry, args.join(", ")).unwrap();
    let (low, high) = match f.result {
        Type::Int => ("y.x", "y.y"),
        Type::Bool => ("u32(y)", "0u"),
        _ => ("y", "0u"),
    };
    writeln!(
        out,
        "    output[row * {ANSWER}u] = {low};\n    output[row * {ANSWER}u + 1u] = {high};\n    output[row * {ANSWER}u + 2u] = u32(bad);\n}}"
    )
    .unwrap();
    Ok(out)
}

/// Statements, one for each operation, so that no expression nests deeply.
struct Printer<'a> {
    function: &'a Function,
    text: String,
    temporaries: usize,
    depth: usize,
    deepest: usize,
}
impl Printer<'_> {
    fn ty(&self, r: &Routine, code: &Ir) -> Type {
        match code {
            Ir::Float(ty, _) => *ty,
            Ir::Int(_) => Type::Int,
            Ir::Bool(_) => Type::Bool,
            Ir::Param(i) => r.parameters[*i],
            Ir::Local(i) => r.locals[*i].0,
            Ir::Global(i) => self.function.globals[*i].result,
            Ir::Call(f, _) => self.function.routines[*f].result,
            Ir::If(parts) => self.ty(r, &parts[1]),
            Ir::Unary(op, ..) => match op {
                Unary::Convert(_, ty) => *ty,
                Unary::Negative(ty) | Unary::Exp(ty) | Unary::Log(ty) => *ty,
                Unary::Not | Unary::Sign(_) => Type::Bool,
                Unary::Minus | Unary::Power(_) => Type::Int,
            },
            Ir::Binary(op, ty, ..) => match op {
                Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => Type::Bool,
                _ => *ty,
            },
        }
    }

    fn line(&mut self, line: &str) {
        for _ in 0..self.depth {
            self.text.push_str("    ");
        }
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn temporary(&mut self) -> String {
        self.temporaries += 1;
        format!("t{}", self.temporaries)
    }

    fn bind(&mut self, value: String) -> String {
        let t = self.temporary();
        self.line(&format!("let {t} = {value};"));
        t
    }

    /// A block definition is a variable with a flag of its own, which a row
    /// only takes over where it reads the variable. So a definition that is
    /// never read cannot send a row to the virtual machine.
    fn routine(&mut self, r: &Routine, signature: &str) {
        writeln!(self.text, "fn {signature} {{").unwrap();
        for (i, (_, code)) in r.locals.iter().enumerate() {
            self.line(&format!("let before{i} = bad;"));
            self.line("bad = false;");
            let value = self.value(r, code);
            self.line(&format!("let v{i} = {value};"));
            self.line(&format!("let bad{i} = bad;"));
            self.line(&format!("bad = before{i};"));
        }
        let value = self.value(r, &r.body);
        self.line(&format!("return {value};"));
        self.text.push_str("}\n");
    }

    /// Print what computes an expression and return what names it.
    fn value(&mut self, r: &Routine, code: &Ir) -> String {
        match code {
            Ir::Float(_, x) => {
                let bits = (*x as f32).to_bits();
                // A subnormal constant sends the row to the virtual machine.
                if (*x as f32).is_subnormal() {
                    self.bind(format!("checked({bits}u)"))
                } else {
                    format!("{bits}u")
                }
            }
            Ir::Int(n) => whole(i64::try_from(*n).expect("refused before printing")),
            Ir::Bool(b) => b.to_string(),
            Ir::Param(i) => format!("p{i}"),
            Ir::Local(i) => {
                self.line(&format!("bad = bad || bad{i};"));
                format!("v{i}")
            }
            Ir::Global(i) => self.bind(format!("g{i}()")),
            Ir::Call(f, args) => {
                let args = args.iter().map(|a| self.value(r, a)).collect::<Vec<_>>();
                self.bind(format!("f{f}({})", args.join(", ")))
            }
            Ir::If(parts) => {
                let [test, yes, no] = &**parts;
                let test = self.value(r, test);
                let t = self.temporary();
                self.line(&format!("var {t}: {};", name(self.ty(r, yes))));
                self.line(&format!("if ({test}) {{"));
                self.depth += 1;
                self.deepest = self.deepest.max(self.depth);
                let yes = self.value(r, yes);
                self.line(&format!("{t} = {yes};"));
                self.depth -= 1;
                self.line("} else {");
                self.depth += 1;
                let no = self.value(r, no);
                self.line(&format!("{t} = {no};"));
                self.depth -= 1;
                self.line("}");
                t
            }
            Ir::Unary(op, x, _) => {
                let x = self.value(r, x);
                let value = match op {
                    Unary::Convert(Type::Int, Type::Float32) => format!("single_of({x})"),
                    Unary::Not => format!("!{x}"),
                    Unary::Negative(_) => format!("{x} ^ 0x80000000u"),
                    Unary::Sign(_) => format!("({x} >> 31u) != 0u"),
                    Unary::Minus => format!("negate_whole({x})"),
                    Unary::Power(n) => format!("power_whole({x}, {n}u)"),
                    Unary::Convert(..) | Unary::Exp(_) | Unary::Log(_) => {
                        unreachable!("refused before printing")
                    }
                };
                self.bind(value)
            }
            Ir::Binary(op, ty, operands, _) => {
                let [a, b] = &**operands;
                let (a, b) = (self.value(r, a), self.value(r, b));
                let kind = match ty {
                    Type::Float32 => "float",
                    Type::Int => "whole",
                    Type::Bool => "bool",
                    Type::Float64 => unreachable!("refused before printing"),
                };
                let value = match (op, ty) {
                    (Op::Eq, Type::Bool) => format!("{a} == {b}"),
                    (Op::Ne, Type::Bool) => format!("{a} != {b}"),
                    (Op::Eq, _) => format!("equal_{kind}({a}, {b})"),
                    (Op::Ne, _) => format!("!equal_{kind}({a}, {b})"),
                    (Op::Lt, _) => format!("less_{kind}({a}, {b})"),
                    (Op::Gt, _) => format!("less_{kind}({b}, {a})"),
                    // No operand is NaN, or the row is flagged already.
                    (Op::Le, _) => format!("!less_{kind}({b}, {a})"),
                    (Op::Ge, _) => format!("!less_{kind}({a}, {b})"),
                    (Op::Max, _) => format!("larger_{kind}({a}, {b})"),
                    (Op::Min, _) => format!("smaller_{kind}({a}, {b})"),
                    (Op::Add, _) => format!("add_{kind}({a}, {b})"),
                    (Op::Sub, _) => format!("subtract_{kind}({a}, {b})"),
                    (Op::Mul, _) => format!("multiply_{kind}({a}, {b})"),
                    (Op::Div, _) => format!("divide_{kind}({a}, {b})"),
                    _ => unreachable!("lowering admits no other operator"),
                };
                self.bind(value)
            }
        }
    }
}
