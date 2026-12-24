//! Functions give the same answers and errors before and after they get
//! machine code that keeps numbers in registers.
use std::{path::Path, process::Command};

const NAMES: &str = "
...std::prelude.
...std::collections.
{ arange } = std::nn.
{ floor } = std::math.
{ null } = std::json.
";

/// The result of a program, or its problem.
fn outcome(file: &Path, text: &str) -> String {
    std::fs::write(file, text).unwrap();
    let ebo = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["run", file.to_str().unwrap()])
        .output()
        .unwrap();
    let out = String::from_utf8(ebo.stdout).unwrap();
    // The report of a program with more calls lists more checks before it.
    let result = out.find("result = ").map_or("", |at| &out[at..]);
    format!("{result}{}", String::from_utf8(ebo.stderr).unwrap())
}

/// Compare calls in a program where nothing else runs with the same calls
/// after many others.
fn same(functions: &str, often: &str, calls: &[&str]) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("main.ebo");
    for call in calls {
        let run = |count: usize| {
            let first = format!("count([1 for i in arange(0, {count}, 1) if ({often}) == null])");
            let rest = format!("first = {first}.\nif(first == 0, {call}, 0).\n");
            outcome(&file, &format!("{NAMES}{functions}\n{rest}"))
        };
        let (cold, warm) = (run(1), run(60000));
        assert!(!cold.is_empty());
        assert_eq!(cold, warm, "{call}");
    }
}

#[test]
fn numbers() {
    let functions = "
pow(b, n, acc) = if(n == 0, acc, pow(b, n - 1, acc * b)).
split(a, b, n) = if(n == 0, floor(a / b) + -a, split(a, b, n - 1)).";
    let calls = [
        "pow(3, 30, 1)",
        "pow(3, 60, 1)",
        "pow(2.5, 3, 1)",
        "[split(a, b, 1) for a in [-7, -6, 0, 6, 7] for b in [-2, 2, 3]]",
        "split(-9223372036854775808, -1, 1)",
        "split(1, 0, 3)",
    ];
    same(functions, "pow(2, 10, split(4, 2, 1))", &calls);
}

#[test]
fn recursion() {
    let functions = "
sum(n) = if(n == 0, 0, n + sum(n - 1)).
even(n) = if(n == 0, true, odd(n - 1)).
odd(n) = if(n == 0, false, even(n - 1)).";
    let calls = ["sum(3000)", "even(7)", "even(3000)"];
    same(functions, "if(even(4), sum(5), 0)", &calls);
}

#[test]
fn values_of_every_kind() {
    let functions = "
kinds = [\"a\", \"b\", \"\"].
f(a, b) = if(a == b, a, f(a, a)).
find(rows, i, k) = if(rows[i]::k > k, rows[i]::k, find(rows, i + 1, k)).
count_of(xs, i, w, n) = if {
    i == count(xs) => n;
    xs[i] == w => count_of(xs, i + 1, w, n + 1);
    xs[i] == \"bb\" | xs[i] == kinds[2] => count_of(xs, i + 1, w, n + 100);
    xs[i] in [\"zz\", \"é\"] => count_of(xs, i + 1, w, n + 10000);
    else => count_of(xs, i + 1, w, n)
}.
rows = [(k: 0), (k: 1), (k: 5)].
xs = [\"a\", \"bb\", \"ab\", \"\", \"zz\", \"é\", \"a\"].";
    let calls = [
        "[f(\"x\", \"y\"), f(true, false), f([1], [2]), f((a: 1), (a: 2)), f(1.5, 2), f(null, 1)]",
        "find([(a: 9, k: 0), (k: 1, z: 3), (k: 2.5, z: \"a\")], 0, 2)",
        "find([(k: 0), (k: 1)], 0, 2)",
        "find([(k: 0), (j: 1)], 0, 2)",
        "find([(k: \"x\")], 0, 2)",
        "[count_of(xs, 0, w, 0) for w in [\"a\", \"\", \"é\", 1]]",
        "count_of([\"a\", 1, null], 0, \"a\", 0)",
        "count_of([], 0, \"a\", 0)",
    ];
    let often = "f(find(rows, 0, 2), count_of(xs, 0, \"a\", 0))";
    same(functions, often, &calls);
}

#[test]
fn block_definitions() {
    let functions = "
halve(n, k) = {
    even = n - 2 * floor(n / 2) == 0.
    half = floor(n / 2).
    bad = floor(n / 0).
    if { n < 2 => k; even => halve(half, k + 1); n == 77 => bad; else => halve(half + 1, k + half) }
}.";
    let calls = ["halve(12345678901, 0)", "halve(77, 0)", "halve(1.5, 0)"];
    same(functions, "halve(i - 77 * floor(i / 77), 0)", &calls);
}

#[test]
fn declared_types() {
    let functions = "
step(n: Int, last: Bool, name: String): Int = if(last, n, step(n + 1, name == \"x\", name)).
loose(n, name): String = if(n == 0, name, loose(n - 1, name)).";
    let calls = [
        "step(1, false, \"x\")",
        "step(1, false, 2)",
        "step(1.5, false, \"x\")",
        "step(1, 0, \"x\")",
        "[loose(3, \"a\"), loose(3, \"\")]",
        "loose(3, 4)",
    ];
    same(functions, "if(loose(2, \"q\") == \"q\", step(i, false, \"x\"), 0)", &calls);
}
