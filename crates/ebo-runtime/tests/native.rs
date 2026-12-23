//! Machine code against the virtual machine.
use ebo_modules::{Program, Source};
use ebo_runtime::program::{
    Value,
    native::{
        self, Input, Type,
        jit::{Compiled, Outcome},
    },
    vm::Prepared,
};

fn link(text: &str) -> Program {
    Program::link(Source::new("main.ebo", text), |_, p| {
        panic!("unexpected module {p}")
    })
    .unwrap()
}

/// SplitMix64, and whether to write only what Metal can run.
struct Random(u64, bool);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }

    /// An expression of a type over inputs a, b: Float64, m, n: Int, p: Bool
    /// and the block definitions x: Float64, k: Int and q: Bool.
    fn expression(&mut self, ty: Type, depth: usize, names: bool) -> String {
        use Type::{Bool, Float64, Int};
        if depth == 0 {
            let leaf = match (ty, names) {
                (Float64, true) => self.pick(&["a", "b", "x", "Float64(m)", "Float64(0.1)"]),
                (Float64, false) => self.pick(&["a", "b", "Float64(-0.0)", "Float64(3)"]),
                (Int, true) => self.pick(&["m", "n", "k", "2", "-1"]),
                (Int, false) => self.pick(&["m", "n", "7", "0"]),
                (Bool, true) => self.pick(&["p", "q", "true"]),
                (Bool, false) => self.pick(&["p", "false"]),
                (Type::Float32, _) => unreachable!("written as Float64 and renamed"),
            };
            return leaf.into();
        }
        let d = depth - 1;
        let mut of = |ty| self.expression(ty, d, names);
        let (a, b, i, j, p, q) = (
            of(Float64),
            of(Float64),
            of(Int),
            of(Int),
            of(Bool),
            of(Bool),
        );
        let mut form = self.next() % 10;
        if self.1 && ty == Float64 && matches!(form, 3..=5) {
            form = 8;
        }
        let sign = self.pick(&["+", "-", "*", "/", "+", "*"]);
        let whole = self.pick(&["+", "-", "*"]);
        let test = self.pick(&["<", "<=", ">", ">=", "==", "!="]);
        let gate = self.pick(&["&", "|", "implies"]);
        match (ty, form) {
            (Float64, 0) => format!("max({a}, {b})"),
            (Float64, 1) => format!("min({a}, {i})"),
            (Float64, 2) => format!("if({p}, {a}, {b})"),
            (Float64, 3) => format!("exp({a})"),
            (Float64, 4) => format!("log({a})"),
            (Float64, 5) => format!("(({a}) ^ 3)"),
            (Float64, 6) => format!("(-({a}) {sign} {i})"),
            (Float64, 7) => format!("(0.3 {sign} ({a}))"),
            (Float64, _) => format!("(({a}) {sign} ({b}))"),
            (Int, 0) => format!("max({i}, {j})"),
            (Int, 1) => format!("min({i}, {j})"),
            (Int, 2 | 3) => format!("if({p}, {i}, {j})"),
            (Int, 4) => format!("-({i})"),
            (Int, 5) => format!("({i} * 1 + ({j})) ^ 2"),
            (Int, _) => format!("(({i}) {whole} ({j}))"),
            (Bool, 0) => format!("!({p})"),
            (Bool, 1) => format!("signbit({a})"),
            (Bool, 2) => format!("(({p}) == ({q}))"),
            (Bool, 3 | 4) => format!("(({i}) {test} ({j}))"),
            (Bool, 5 | 6) => format!("(({a}) {test} ({b}))"),
            (Bool, 7) => format!("if({p}, {q}, {p})"),
            (Bool, _) => format!("(({p}) {gate} ({q}))"),
            (Type::Float32, _) => unreachable!("written as Float64 and renamed"),
        }
    }

    fn program(&mut self, round: usize, float: Type) -> String {
        let ty = [Type::Float64, Type::Int, Type::Bool][round % 3];
        let depth = 1 + round % 4;
        format!(
            "...std::prelude.
...std::math.
f(a: Float64, b: Float64, m: Int, n: Int, p: Bool): {} = {{
    x = {}.
    k = if(q, m, {}).
    q = {}.
    {}
}}.",
            ty.name(),
            self.expression(Type::Float64, depth.min(2), false),
            self.expression(Type::Int, depth.min(2), false),
            self.expression(Type::Bool, depth.min(2), false),
            self.expression(ty, depth, true),
        )
        .replace("Float64", float.name())
    }

    fn input(&mut self, ty: Type) -> Input {
        let bits = self.next();
        let unit = (bits >> 11) as f64 / (1_u64 << 53) as f64;
        let edges = [0.0, -0.0, 1.0, 1e300, 5e-324, -f64::MAX];
        match (ty, bits % 8) {
            (Type::Bool, n) => Input::Bool(n & 1 == 1),
            (Type::Int, 0) => Input::Int(i64::MIN),
            (Type::Int, 1) => Input::Int(self.next() as i64),
            (Type::Int, _) => Input::Int((self.next() % 21) as i64 - 10),
            (Type::Float32, 0..3) => {
                let edges = [0.0, -0.0, 1.0, 1e38, 1e-45, -f32::MAX];
                Input::Float32(edges[(bits >> 3) as usize % edges.len()])
            }
            (Type::Float32, _) => Input::Float32((unit as f32 - 0.5) * 8.0),
            (Type::Float64, 0..3) => Input::Float64(edges[(bits >> 3) as usize % edges.len()]),
            (Type::Float64, _) => Input::Float64((unit - 0.5) * 8.0),
        }
    }
}

#[test]
fn generated_double_functions_agree() {
    generated_functions_agree(Type::Float64);
}
#[test]
fn generated_single_functions_agree() {
    generated_functions_agree(Type::Float32);
}

fn generated_functions_agree(float: Type) {
    let inputs = [float, float, Type::Int, Type::Int, Type::Bool];
    let mut random = Random(5, false);
    let (mut values, mut errors, mut outgrown, mut refused) = (0, 0, 0, 0);
    for round in 0..300 {
        let ty = [Type::Float64, Type::Int, Type::Bool][round % 3];
        let depth = 1 + round % 4;
        let program = format!(
            "...std::prelude.\n...std::math.
f(a: Float64, b: Float64, m: Int, n: Int, p: Bool): {} = {{
    x = {}.
    k = if(q, m, {}).
    q = {}.
    {}
}}.",
            ty.name(),
            random.expression(Type::Float64, depth.min(2), false),
            random.expression(Type::Int, depth.min(2), false),
            random.expression(Type::Bool, depth.min(2), false),
            random.expression(ty, depth, true),
        );
        let linked = link(&program.replace("Float64", float.name()));
        // Constant parts can be undefined, such as a power of zero over zero.
        let Ok(f) = native::lower(&linked, "f") else {
            refused += 1;
            continue;
        };
        let mut code = Compiled::new(&f).unwrap();
        let mut vm = Prepared::new(&linked);
        for _ in 0..12 {
            let row = inputs.map(|t| random.input(t));
            let expected = native::reference(&mut vm, "f", &row);
            match (code.call(&row).unwrap(), expected) {
                (Outcome::Value(x), Ok(y)) if x.to_string() == y => values += 1,
                (Outcome::Error(x), Err(y)) if x == y => errors += 1,
                (Outcome::Outgrown, _) => outgrown += 1,
                (x, y) => panic!("{x:?} is not {y:?} for {row:?} in\n{program}"),
            }
        }
    }
    println!("{values} values, {errors} errors, {outgrown} outgrown, {refused} refused");
    assert!(values > 1500 && errors > 100 && outgrown > 20 && refused < 60);
}

#[test]
fn hot_calls_switch_to_machine_code() {
    let program = link(
        "...std::prelude.
square(x) = x * x.
cube(n: Int): Int = n * n * n.
half(n: Int): Rational = n / 2.
inverse(x: Float64): Float64 = 1 / x.
squares(xs) = [square(x) for x in xs].
cubes(xs) = [cube(x) for x in xs].
halves(xs) = [half(x) for x in xs].
inverses(xs) = [inverse(x) for x in xs].
",
    );
    let mut plain = Prepared::new(&program);
    let mut fast = Prepared::new(&program);
    fast.enable_jit();
    let whole = (0..60).map(Value::Integer).collect::<Vec<_>>();
    let mut large = whole.clone();
    large.push(Value::Integer(i64::MAX));
    let float = |x: f64| {
        Value::Float(
            ebo_runtime::tensor::Float::new(ebo_runtime::tensor::Precision::Float64, x).unwrap(),
        )
    };
    let real = (0..60)
        .map(|i| float(f64::from(i) + 0.5))
        .collect::<Vec<_>>();
    let mut zero = real.clone();
    zero.push(float(0.0));
    let mut both = |name: &str, xs: &[Value]| {
        let run = |vm: &mut Prepared<'_>| {
            let args = vec![Value::List(xs.iter().cloned().collect())];
            match vm.call(name, args) {
                Ok((Value::List(ys), _)) => Ok(ys
                    .iter()
                    .map(|y| format!("{:?}", y.kind()) + &text(y))
                    .collect::<Vec<_>>()),
                Ok(_) => panic!("expected a list"),
                Err(e) => Err(e.to_string()),
            }
        };
        let expected = run(&mut plain);
        assert_eq!(run(&mut fast), expected, "{name}");
        expected
    };
    both("squares", &whole).unwrap();
    both("squares", &real).unwrap();
    both("cubes", &large).unwrap();
    both("halves", &whole).unwrap();
    // The failure keeps the evaluator's full explanation.
    assert!(
        both("inverses", &zero)
            .unwrap_err()
            .contains("calling inverse")
    );

    let report = fast.jit_report().unwrap();
    let compiled = report["compiled"].to_string();
    assert!(report["nativeCalls"].as_u64().unwrap() > 150, "{report}");
    assert_eq!(report["returnedToVm"], 2, "{report}");
    assert!(
        compiled.contains("square(Float64)\",\"square(Int)")
            && compiled.contains("cube(Int)")
            && compiled.contains("inverse(Float64)")
    );
    assert!(
        report["refused"]["half(Int)"]
            .as_str()
            .unwrap()
            .contains("exact fraction")
    );
}

fn text(value: &Value) -> String {
    match value {
        Value::Float(x) => format!("{:?}", x.value()),
        Value::Integer(n) => n.to_string(),
        Value::Exact(a) => a.to_string(),
        _ => panic!("expected a number"),
    }
}

/// Stands in for the Metal compiler, so that the generated kernel also runs
/// where there is no GPU. It checks what the kernel says, not how a GPU rounds.
const SHIM: &str = "#include <cstdint>
#include <cstdio>
#include <cstring>
typedef unsigned char uchar;
typedef unsigned int uint;
typedef unsigned long ulong;
#define thread
#define device
#define kernel
template <class T, class F> static T as_type(F from) {
    T to;
    memcpy(&to, &from, sizeof to);
    return to;
}
";

fn word(x: Input) -> u64 {
    match x {
        Input::Float32(x) => x.to_bits().into(),
        Input::Float64(x) => x.to_bits(),
        Input::Int(n) => n as u64,
        Input::Bool(b) => b.into(),
    }
}

#[cfg(unix)]
#[test]
fn generated_kernels_agree() {
    use std::{io::Write, process::Command};
    let inputs = [
        Type::Float32,
        Type::Float32,
        Type::Int,
        Type::Int,
        Type::Bool,
    ];
    let mut random = Random(11, true);
    let mut source = String::from(SHIM);
    let mut programs = vec![];
    for round in 0..120 {
        let linked = link(&random.program(round, Type::Float32));
        let Ok(f) = native::lower(&linked, "f") else {
            continue;
        };
        let kernel = f.metal().unwrap();
        let kernel = kernel
            .replace("#include <metal_stdlib>", "")
            .replace("using namespace metal;", "");
        source += &format!("namespace k{} {{\n{kernel}\n}}\n", programs.len());
        programs.push(linked);
    }
    // A long chain of definitions, each reading the one before three times,
    // and a failing one that only some rows read.
    let mut chain = String::from(
        "...std::prelude.
f(a: Float32, b: Float32, m: Int, n: Int, p: Bool): Float32 = {
    broken = a / 0.
    x0 = a.
",
    );
    for i in 1..12 {
        let x = format!("x{}", i - 1);
        chain += &format!("    x{i} = max({x} * 0.5 + b, min({x}, 1)) - {x} / 3.\n");
    }
    chain += "    if(p, broken, x11)\n}.";
    let guarded = programs.len();
    let linked = link(&chain);
    let kernel = native::lower(&linked, "f").unwrap().metal().unwrap();
    let kernel = kernel
        .replace("#include <metal_stdlib>", "")
        .replace("using namespace metal;", "");
    source += &format!("namespace k{guarded} {{\n{kernel}\n}}\n");
    programs.push(linked);
    source += "int main() {
    ulong which, in[5], out;
    uchar flag;
    while (scanf(\"%lu %lu %lu %lu %lu %lu\", &which, in, in + 1, in + 2, in + 3, in + 4) == 6) {
        switch (which) {
";
    for i in 0..programs.len() {
        source += &format!("        case {i}: k{i}::ebo_rows(in, &out, &flag, 0); break;\n");
    }
    source += "        }
        printf(\"%lu %u\\n\", out, flag);
    }
}
";
    let dir = tempfile::tempdir().unwrap();
    let (code, binary) = (dir.path().join("kernels.cpp"), dir.path().join("kernels"));
    std::fs::write(&code, source).unwrap();
    let built = Command::new("c++")
        .args(["-std=c++17", "-ffp-contract=off", "-Wno-attributes", "-o"])
        .arg(&binary)
        .arg(&code)
        .output()
        .expect("a C++ compiler");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    let rows = (0..programs.len())
        .flat_map(|i| (0..12).map(move |_| i))
        .map(|i| (i, inputs.map(|t| random.input(t))))
        .collect::<Vec<_>>();
    let file = dir.path().join("rows");
    let mut text = std::fs::File::create(&file).unwrap();
    for (i, row) in &rows {
        let words = row.map(|x| word(x).to_string()).join(" ");
        writeln!(text, "{i} {words}").unwrap();
    }
    let out = Command::new(&binary)
        .stdin(std::fs::File::open(&file).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = String::from_utf8(out.stdout).unwrap();
    let (mut same, mut flagged, mut skipped) = (0, 0, 0);
    for ((i, row), line) in rows.iter().zip(out.lines()) {
        let (value, flag) = line.split_once(' ').unwrap();
        // Not reading the failing definition must not cost the row its place.
        if *i == guarded && row[4] == Input::Bool(false) && flag == "0" {
            skipped += 1;
        }
        if flag != "0" {
            flagged += 1;
            continue;
        }
        let value: u64 = value.parse().unwrap();
        let expected = native::reference(&mut Prepared::new(&programs[*i]), "f", row);
        let found = expected.as_ref().ok().and_then(|text| {
            let ty = if matches!(text.as_str(), "true" | "false") {
                Type::Bool
            } else if text.contains(['.', 'e']) {
                Type::Float32
            } else {
                Type::Int
            };
            Input::parse(ty, text)
        });
        assert_eq!(found.map(word), Some(value), "{expected:?} for {row:?}");
        same += 1;
    }
    println!("{same} values, {flagged} flagged");
    assert_eq!(same + flagged, rows.len());
    assert!(skipped > 0);
    assert!(same > 700, "{same} values, {flagged} flagged");
}
