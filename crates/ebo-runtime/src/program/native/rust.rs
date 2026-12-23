//! Print a lowered function as Rust source for an ahead-of-time compiler.
//! Whole numbers take 128 bits here.
use super::{Function, Ir, Op, Routine, Type, Unary};
use std::fmt::Write;

const PRELUDE: &str = include_str!("prelude.rs");

fn name(ty: Type) -> &'static str {
    match ty {
        Type::Float32 => "f32",
        Type::Float64 => "f64",
        Type::Int => "i128",
        Type::Bool => "bool",
    }
}

/// The module of the prelude that holds a floating type's operations.
fn helpers(ty: Type) -> &'static str {
    if ty == Type::Float32 {
        "single"
    } else {
        "double"
    }
}

pub(super) fn emit(f: &Function) -> String {
    let mut out = format!("{PRELUDE}\nconst SITES: &[&str] = &{:?};\n", f.sites);
    for (i, g) in f.globals.iter().enumerate() {
        writeln!(
            out,
            "/// {}\nfn g{i}() -> R<{1}> {{\n    static VALUE: Once<R<{1}>> = Once::new();\n    *VALUE.get_or_init(|| {{ {2} }})\n}}",
            g.name,
            name(g.result),
            body(g)
        )
        .unwrap();
    }
    for (i, r) in f.routines.iter().enumerate() {
        let parameters = r
            .parameters
            .iter()
            .enumerate()
            .map(|(i, ty)| format!("p{i}: {}", name(*ty)))
            .collect::<Vec<_>>();
        writeln!(
            out,
            "/// {}\nfn f{i}({}) -> R<{}> {{\n{}\n}}",
            r.name,
            parameters.join(", "),
            name(r.result),
            body(r)
        )
        .unwrap();
    }
    let usage = f
        .parameters
        .iter()
        .map(|(n, t)| format!("{n}:{}", t.name()))
        .collect::<Vec<_>>();
    let usage = if usage.is_empty() {
        "no arguments".into()
    } else {
        usage.join(" ")
    };
    writeln!(
        out,
        "const USAGE: &str = {:?};\nconst ARITY: usize = {};",
        format!("{} takes {usage}", f.name),
        f.parameters.len()
    )
    .unwrap();
    out.push_str("fn row(args: &[&str]) -> Result<String, String> {\n");
    for (i, (label, ty)) in f.parameters.iter().enumerate() {
        let read = ty.name().to_lowercase();
        writeln!(out, "    let a{i} = read_{read}({label:?}, args[{i}])?;").unwrap();
    }
    let args = (0..f.parameters.len()).map(|i| format!("a{i}"));
    writeln!(
        out,
        "    f{}({}).map(|v| format!(\"{{v:?}}\")).map_err(|e| e.to_string())\n}}",
        f.entry,
        args.collect::<Vec<_>>().join(", ")
    )
    .unwrap();
    out
}

/// A block definition is computed where it stands and keeps its failure,
/// which counts only where the definition is read. Definitions that run on
/// first use would be inlined into every reader, and rustc would take
/// exponentially long over a chain of them.
fn body(r: &Routine) -> String {
    let mut out = String::new();
    for (i, (ty, code)) in r.locals.iter().enumerate() {
        writeln!(
            out,
            "    let v{i} = (|| -> R<{}> {{ Ok({}) }})();",
            name(*ty),
            expression(code)
        )
        .unwrap();
    }
    write!(out, "    Ok({})", expression(&r.body)).unwrap();
    out
}

fn expression(code: &Ir) -> String {
    match code {
        Ir::Float(Type::Float32, x) => format!("({:?}f32)", *x as f32),
        Ir::Float(_, x) => format!("({x:?}f64)"),
        Ir::Int(n) => format!("({n}i128)"),
        Ir::Bool(b) => b.to_string(),
        Ir::Param(i) => format!("p{i}"),
        Ir::Local(i) => format!("v{i}?"),
        Ir::Global(i) => format!("g{i}()?"),
        Ir::Call(f, args) => {
            let args = args.iter().map(expression).collect::<Vec<_>>();
            format!("f{f}({})?", args.join(", "))
        }
        Ir::If(parts) => {
            let [test, a, b] = &**parts;
            format!(
                "(if {} {{ {} }} else {{ {} }})",
                expression(test),
                expression(a),
                expression(b)
            )
        }
        Ir::Unary(op, x, site) => {
            let x = expression(x);
            match op {
                // The evaluator rounds a whole number to Float64 on the way.
                Unary::Convert(Type::Int, Type::Float32) => format!("(({x} as f64) as f32)"),
                Unary::Convert(Type::Float64, Type::Float32) => {
                    format!("single::finite({x} as f32, {site})?")
                }
                Unary::Convert(_, to) => format!("({x} as {})", name(*to)),
                Unary::Not => format!("(!{x})"),
                Unary::Negative(_) => format!("(-{x})"),
                Unary::Sign(ty) => format!("{}::is_sign_negative({x})", name(*ty)),
                Unary::Exp(ty) => format!("{}::exp({x}, {site})?", helpers(*ty)),
                Unary::Log(ty) => format!("{}::log({x}, {site})?", helpers(*ty)),
                Unary::Minus => format!("whole(i128::checked_neg({x}), {site})?"),
                Unary::Power(n) => format!("whole(i128::checked_pow({x}, {n}), {site})?"),
            }
        }
        Ir::Binary(op, ty, operands, site) => {
            let [a, b] = &**operands;
            let (a, b) = (expression(a), expression(b));
            match (op, ty) {
                (Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge, _) => {
                    format!("({a} {} {b})", op.label())
                }
                (Op::Add | Op::Sub | Op::Mul, Type::Float32 | Type::Float64) => {
                    let m = helpers(*ty);
                    format!("{m}::finite({a} {} {b}, {site})?", op.label())
                }
                (Op::Div, _) => format!("{}::divide({a}, {b}, {site})?", helpers(*ty)),
                (Op::Pow, _) => format!("{}::power({a}, {b}, {site})?", helpers(*ty)),
                (Op::Max, Type::Float32 | Type::Float64) => {
                    format!("{}::larger({a}, {b})", helpers(*ty))
                }
                (Op::Min, Type::Float32 | Type::Float64) => {
                    format!("{}::smaller({a}, {b})", helpers(*ty))
                }
                (Op::Max, _) => format!("i128::max({a}, {b})"),
                (Op::Min, _) => format!("i128::min({a}, {b})"),
                (Op::Add, _) => format!("whole(i128::checked_add({a}, {b}), {site})?"),
                (Op::Sub, _) => format!("whole(i128::checked_sub({a}, {b}), {site})?"),
                (Op::Mul, _) => format!("whole(i128::checked_mul({a}, {b}), {site})?"),
                _ => unreachable!("lowering admits no other operator"),
            }
        }
    }
}
