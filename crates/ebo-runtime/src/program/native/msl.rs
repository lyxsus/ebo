//! Print a lowered function as a Metal compute kernel that computes one row
//! per thread. A row that meets anything out of the ordinary raises its flag,
//! and the virtual machine computes that row instead. The kernel never has to
//! explain a failure, only to notice it.
//!
//! Metal guarantees correctly rounded `+ - * /` but may flush subnormal values
//! to zero, so a row with a subnormal input or result is flagged too.
use super::{Function, Ir, Op, Routine, Type, Unary};
use std::fmt::Write;

const PRELUDE: &str = include_str!("prelude.metal");

fn name(ty: Type) -> &'static str {
    match ty {
        Type::Float32 => "float",
        Type::Int => "long",
        Type::Bool => "bool",
        Type::Float64 => unreachable!("refused before printing"),
    }
}

/// Why Metal cannot run this function with the virtual machine's results.
fn refusal(f: &Function) -> Option<&'static str> {
    fn visit(code: &Ir) -> Option<&'static str> {
        match code {
            Ir::Float(Type::Float64, _) => Some("Apple GPUs have no Float64. Use Float32"),
            Ir::Int(n) if i64::try_from(*n).is_err() => Some("a constant needs more than 64 bits"),
            Ir::Float(..) | Ir::Int(_) | Ir::Bool(_) | Ir::Param(_) => None,
            Ir::Local(_) | Ir::Global(_) => None,
            Ir::Call(_, args) => args.iter().find_map(visit),
            Ir::If(parts) => parts.iter().find_map(visit),
            Ir::Unary(Unary::Exp(_) | Unary::Log(_), ..) => Some(
                "Metal's exp and log are only approximate, so their results would differ from the virtual machine",
            ),
            Ir::Unary(_, x, _) => visit(x),
            Ir::Binary(Op::Pow, Type::Float32 | Type::Float64, ..) => {
                Some("a floating power. Write the multiplications")
            }
            Ir::Binary(_, Type::Float64, ..) => Some("Apple GPUs have no Float64. Use Float32"),
            Ir::Binary(_, _, operands, _) => operands.iter().find_map(visit),
        }
    }
    let types = f.routines.iter().chain(&f.globals).flat_map(|r| {
        r.parameters
            .iter()
            .chain([&r.result])
            .chain(r.locals.iter().map(|(t, _)| t))
    });
    if types.clone().any(|t| *t == Type::Float64) {
        return Some("Apple GPUs have no Float64. Use Float32");
    }
    f.routines
        .iter()
        .chain(&f.globals)
        .flat_map(|r| r.locals.iter().map(|(_, c)| c).chain([&r.body]))
        .find_map(visit)
}

pub(super) fn emit(f: &Function) -> Result<String, String> {
    if let Some(reason) = refusal(f) {
        return Err(format!("cannot run {} on Metal: {reason}", f.name));
    }
    let mut out = String::from(PRELUDE);
    // A module definition and a function can each call the other, and both
    // lists are in dependency order only within themselves.
    for (i, g) in f.globals.iter().enumerate() {
        writeln!(out, "static {} g{i}(thread bool& bad);", name(g.result)).unwrap();
    }
    for (i, r) in f.routines.iter().enumerate() {
        writeln!(out, "static {};", header(i, r)).unwrap();
    }
    for (i, g) in f.globals.iter().enumerate() {
        routine(
            &mut out,
            &format!("g{i}"),
            g,
            &format!("{} g{i}(thread bool& bad)", name(g.result)),
        );
    }
    for (i, r) in f.routines.iter().enumerate() {
        routine(&mut out, &format!("f{i}"), r, &header(i, r));
    }
    out.push_str(
        "kernel void ebo_rows(device const ulong* input [[buffer(0)]],\n    device ulong* output [[buffer(1)]],\n    device uchar* flags [[buffer(2)]],\n    uint row [[thread_position_in_grid]]) {\n    bool bad = false;\n",
    );
    let arity = f.parameters.len();
    for (i, (_, ty)) in f.parameters.iter().enumerate() {
        writeln!(
            out,
            "    {} a{i} = read_{}(input[ulong(row) * {arity} + {i}], bad);",
            name(*ty),
            name(*ty)
        )
        .unwrap();
    }
    let mut args = (0..arity).map(|i| format!("a{i}")).collect::<Vec<_>>();
    args.push("bad".into());
    writeln!(
        out,
        "    output[row] = word(f{}({}));\n    flags[row] = bad ? 1 : 0;\n}}",
        f.entry,
        args.join(", ")
    )
    .unwrap();
    Ok(out)
}

fn header(i: usize, r: &Routine) -> String {
    let mut parameters = r
        .parameters
        .iter()
        .enumerate()
        .map(|(i, ty)| format!("{} p{i}", name(*ty)))
        .collect::<Vec<_>>();
    parameters.push("thread bool& bad".into());
    format!("{} f{i}({})", name(r.result), parameters.join(", "))
}

/// Block definitions run once, on first use. Each becomes a function over a
/// frame that holds the arguments and the values computed so far.
fn routine(out: &mut String, label: &str, r: &Routine, signature: &str) {
    let framed = !r.locals.is_empty();
    if framed {
        writeln!(out, "struct frame_{label} {{").unwrap();
        for (i, ty) in r.parameters.iter().enumerate() {
            writeln!(out, "    {} p{i};", name(*ty)).unwrap();
        }
        for (i, (ty, _)) in r.locals.iter().enumerate() {
            writeln!(out, "    {} v{i};\n    bool k{i};", name(*ty)).unwrap();
        }
        out.push_str("};\n");
        for (i, (ty, code)) in r.locals.iter().enumerate() {
            writeln!(
                out,
                "static {} {label}_{i}(thread frame_{label}& s, thread bool& bad) {{\n    if (!s.k{i}) {{\n        s.v{i} = {};\n        s.k{i} = true;\n    }}\n    return s.v{i};\n}}",
                name(*ty),
                expression(code, label, true)
            )
            .unwrap();
        }
    }
    writeln!(out, "static {signature} {{").unwrap();
    if framed {
        writeln!(out, "    frame_{label} s;").unwrap();
        for i in 0..r.parameters.len() {
            writeln!(out, "    s.p{i} = p{i};").unwrap();
        }
        for i in 0..r.locals.len() {
            writeln!(out, "    s.k{i} = false;").unwrap();
        }
    }
    writeln!(
        out,
        "    return {};\n}}",
        expression(&r.body, label, framed)
    )
    .unwrap();
}

fn expression(code: &Ir, label: &str, framed: bool) -> String {
    let inner = |code: &Ir| expression(code, label, framed);
    match code {
        // The bits, so that no decimal text is rounded on the way.
        Ir::Float(_, x) => format!("as_type<float>({}u)", (*x as f32).to_bits()),
        Ir::Int(n) if *n == i128::from(i64::MIN) => "(-9223372036854775807L - 1L)".into(),
        Ir::Int(n) => format!("({n}L)"),
        Ir::Bool(b) => b.to_string(),
        Ir::Param(i) if framed => format!("s.p{i}"),
        Ir::Param(i) => format!("p{i}"),
        Ir::Local(i) => format!("{label}_{i}(s, bad)"),
        Ir::Global(i) => format!("g{i}(bad)"),
        Ir::Call(f, args) => {
            let mut args = args.iter().map(inner).collect::<Vec<_>>();
            args.push("bad".into());
            format!("f{f}({})", args.join(", "))
        }
        Ir::If(parts) => {
            let [test, a, b] = &**parts;
            format!("({} ? {} : {})", inner(test), inner(a), inner(b))
        }
        Ir::Unary(op, x, _) => {
            let x = inner(x);
            match op {
                Unary::Convert(Type::Int, Type::Float32) => format!("single_of({x}, bad)"),
                Unary::Not => format!("(!{x})"),
                Unary::Negative(_) => format!("(-{x})"),
                Unary::Sign(_) => format!("((as_type<uint>({x}) >> 31) != 0u)"),
                Unary::Minus => format!("negate({x}, bad)"),
                Unary::Power(n) => format!("power({x}, {n}u, bad)"),
                Unary::Convert(..) | Unary::Exp(_) | Unary::Log(_) => {
                    unreachable!("refused before printing")
                }
            }
        }
        Ir::Binary(op, ty, operands, _) => {
            let [a, b] = &**operands;
            let (a, b) = (inner(a), inner(b));
            let call = |f: &str| format!("{f}({a}, {b}, bad)");
            match (op, ty) {
                (Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge, _) => {
                    format!("({a} {} {b})", op.label())
                }
                // On a tie the left operand stays, which shows on a zero.
                (Op::Max, _) => format!("larger({a}, {b})"),
                (Op::Min, _) => format!("smaller({a}, {b})"),
                (Op::Add, _) => call("add"),
                (Op::Sub, _) => call("subtract"),
                (Op::Mul, _) => call("multiply"),
                (Op::Div, _) => call("divide"),
                _ => unreachable!("lowering admits no other operator"),
            }
        }
    }
}
