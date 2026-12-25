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
        // Two equal reports of bad syntax would say nothing.
        assert!(!cold.contains("[S0"), "{cold}");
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
fn fractions() {
    let functions = "
{ toJson } = std::json.
grow(x, n) = if(n == 0, x, grow(x * 1.5 - x / 3 + 1/7, n - 1)).
half(n) = n / 2.
step(s, i) = if(s * 3 > 5, s / 3, s + 1 / 3).
mean(a, b) = (a + b) / 2.
pick(xs, a, b) = xs[mean(a, b)].
sign(x) = if { x < 0 => -x; x == 1/2 => 0.5; x >= 5/2 => floor(x / 0.3); else => x }.
total(rows, i, s) = if(i == count(rows), s, total(rows, i + 1, s + rows[i]::price * rows[i]::n)).
rows = [(price: 0.25, n: 3), (price: 1/3, n: 6), (price: 2, n: 1)].
wide(n, x) = if(n == 0, x, wide(n - 1, x / 1000003)).
tenth(s, k) = s + k * 0.1.
less(s, k) = s * 3 / 2 - k.
r(x: Rational): Rational = x * x - 1/4.
all(x) = [sign(x), half(x), [x == 1.0, x == 1, x == 0.5, x <= 1/2, 0 > x], (x: x, y: x * 0)].
two(x) = (total(rows, 0, x), wide(2, x), r(x), pick([7, 8, 9], 1, 3), grow(x, 3)).";
    let often = "[all(i / 4), all(i * 0.25), two(i / 2), iterate(0, 3, tenth), iterate(i / 3, 2, step)]";
    let calls = [
        "[all(x) for x in [0, 1, -1, 1/2, 0.5, -0.5, 1.0, 7/2, 2.75, -7/3, 9007199254740993, 0.0]]",
        "[two(x) for x in [0, 1, -1, 1/2, 0.5, -0.5, 1.0, 7/2, 0.0]]",
        "all(0.0 * -1)",
        "[wide(n, 1) for n in [1, 2, 3, 5, 9]]",
        "wide(4, 1.5)",
        "grow(0.1, 60)",
        "pick([7, 8, 9], 1, 2)",
        "half(1) / half(0)",
        "mean(1, \"a\")",
        "[mean(x, Float64(3)) for x in [1, 2]]",
        "r(\"a\")",
        "iterate(1/2, 50, less)",
        "iterate(0, 9, step)",
        "[k * 0.25 for k in arange(-3, 3, 1)]",
        "toJson([k / 4 for k in arange(-3, 3, 1)])",
    ];
    for call in calls {
        same(functions, often, &[call]);
    }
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
    same(
        functions,
        "if(loose(2, \"q\") == \"q\", step(i, false, \"x\"), 0)",
        &calls,
    );
}

#[test]
fn made_values() {
    let functions = "
move(p, n) = if(n == 0, p, move((x: p::x + n, y: p::x, tag: p::tag), n - 1)).
nest(p, n) = if(n == 0, p, (inner: nest((n: n, last: p), n - 1), n: n)).
swap(a, b, n) = if(n == 0, [a, b], swap(b, a, n - 1)).
mixed(n, v) = if { n == 0 => v; n == 1 => mixed(0, [v, n]); v == n => \"same\"; else => mixed(n - 1, v) }.
pick(xs, n) = if(xs[0] == n, xs, pick([xs[0] + 1, xs, (n: n)], n)).
all(n) = [move((x: n, y: 0, tag: \"t\"), 3), nest(n, 3), swap([n], (a: n), 3), mixed(4, 3), mixed(4, 7), mixed(4, \"4\")].";
    let calls = [
        "all(1)",
        "all(2.5)",
        "move((x: 9223372036854775800, y: 0, tag: null), 9)",
        "move((x: 1, y: 0, tag: null), 9000)",
        "count(pick([0], 2500))",
        "nest([], 200)",
        "move((x: 1, y: 0), 3)",
        "move((x: \"a\", y: 0, tag: 1), 3)",
        "[swap(1, \"a\", 5), swap(1, 2, 4), swap(true, 1, 3)]",
    ];
    same(
        functions,
        "if(count(all(i)) == 6, count(pick([0], 2)), 0)",
        &calls,
    );
}

#[test]
fn loops_of_steps() {
    let functions = "
step(s, i) = if(s::a > 10, (a: 0, b: s::b + 1), (a: s::a + i, b: s::b)).
add(s, i) = s + i.
half(s: Int, i): Int = if(s < 2, 1000000, floor(s / 2)).
turn(s, i) = if(s == i, [s], if(i == 50000, \"end\", s)).
fall(s, i) = if(i == 50000, s[0], s).";
    let calls = [
        "iterate((a: 0, b: 0), 70000, step)",
        "iterate((a: 0), 70000, step)",
        "iterate(0, 70000, add)",
        "iterate(0.5, 70000, add)",
        "iterate(9223372036854775000, 70000, add)",
        "iterate(5, 70000, half)",
        "iterate(1.5, 70000, half)",
        "iterate(-1, 70000, turn)",
        "iterate(60000, 70000, turn)",
        "iterate([[1], 2], 70000, fall)",
        "iterate(1, 70000, fall)",
        "iterate(1, 0, add)",
    ];
    same(functions, "0", &calls);
}

#[test]
fn list_expressions() {
    let functions = "
sq(x, k) = if(x > k, x * x, k - x).
one(xs, k) = [sq(x, k) for x in xs if x > k].
two(xs, k) = [(a: x, b: [y, k]) for x in xs for y in arange(0, 6, 2) if y > x].
deep(xs, k) = [count([y for y in xs if y > x]) + k for x in xs].
back(n, xs) = if(n == 0, xs, back(n - 1, [if(x == n, 0, x) for x in xs])).
steps(n, a, b) = [x for x in arange(a, b, n)].
late(xs, k) = {
    big = [k, count(xs)].
    [(x: x, at: if(x > 1, big, null), b: [big, x]) for x in xs]
}.
all(k) = [one([1, 2, 3], k), two([1, 2, 3], k), deep([1, 2, 3], k), back(3, [1, 2, 3]), late([1, 2], k), steps(2, 1, 8)].";
    let calls = [
        "all(1)",
        "[one([], 1), one([1, 2.5, 3], 0), one([1, 2.5], 0.5)]",
        "one([1, \"a\"], 0)",
        "one(\"abc\", 0)",
        "one((1, 2), 0)",
        "one([4000000000], 0)",
        "one([1, 4000000000, 5], 0)",
        "[two([1, null], 2), 1]",
        "deep(arange(0, 60, 1), 1)",
        "deep([true, 1], 1)",
        "back(4000, [1, 2, \"x\", [3]])",
        "late(arange(0, 5000, 1), \"k\")[4321]",
        "late([\"a\"], 1)",
        "[steps(3, 0, 10), steps(1, 5, 5)]",
        "steps(0, 0, 5)",
        "steps(1, 5, 0)",
        "steps(1, -1, 5)",
        "steps(1.5, 0, 5)",
        "steps(1, 0, 4000000)",
        "one(arange(0, 40000, 1), 39990)",
    ];
    same(functions, "count(all(i))", &calls);
}

#[test]
fn functions_of_the_language() {
    let functions = "
grow(xs, n) = if(n == 0, xs, grow(concat(xs, [n]), n - 1)).
text(s, n) = if(n == 0, s, text(concat(s, \"x\"), n - 1)).
step(s, i) = concat(s, [i]).
nest(n) = count(iterate([], n, step)).
sums(xs, n) = if(n == 0, sum(xs), sums(concat(xs, [n]), n - 1)).
all(k) = [grow([k], 3), text(\"a\", 2), nest(3), sums([k], 2)].";
    let calls = [
        "all(1)",
        "[all(1), sums([1.5], 2)]",
        "grow(1, 2)",
        "text([1], 2)",
        "text(1, 2)",
        "count(grow([], 9000))",
        "count(split(text(\"\", 5000), \"xx\"))",
        "[nest(0), nest(5000)]",
        "nest(-1)",
        "nest(1.5)",
        "nest(\"a\")",
        "sums([\"a\"], 1)",
    ];
    same(functions, "count(all(i))", &calls);
}

#[test]
fn functions_of_blocks() {
    let functions = "
flat(lists) = {
    add(all, i) = concat(all, lists[i]).
    iterate([], count(lists), add)
}.
hunt(xs, k) = {
    start = k + 1.
    last = count(xs) - 1.
    go(i) = when { i > last: start; xs[i] == k: i; otherwise: go(i + 1); }.
    go(0)
}.
turns(n, k) = {
    even(i) = if(i == 0, k, odd(i - 1)).
    odd(i) = if(i == 0, [k], even(i - 1)).
    [even(n), odd(n)]
}.
deep(xs, k) = {
    outer(s, i) = {
        inner(t, j) = t + xs[j] * k + i.
        s + iterate(0, count(xs), inner)
    }.
    iterate(0, 4, outer)
}.
all(k) = [flat([[k], [2, 3]]), hunt([1, 2, 3], k), turns(3, k), deep([1, 2, 3], k)].";
    let calls = [
        "all(1)",
        "all(2.5)",
        "[flat([[1], 2]), 0]",
        "flat([\"a\", \"b\"])",
        "[hunt([1, 2], \"a\"), hunt([], 2)]",
        "hunt([\"a\", 2], \"a\")",
        "turns(3000, \"z\")",
        "deep([1, \"a\"], 2)",
        "deep([4000000000], 4000000000)",
    ];
    same(functions, "count(all(i))", &calls);
}

/// Loops that take long enough to run on several cores.
#[test]
fn long_loops() {
    let functions = "
steps(n, k) = if {
    n == 1 => k;
    n - 2 * floor(n / 2) == 0 => steps(floor(n / 2), k + 1);
    else => steps(3 * n + 1, k + 1)
}.
rows = [(id: i, at: (i - 5 * floor(i / 5), \"x\")) for i in arange(0, 3000, 1)].
xs = [n + 0 * steps(n, 0) for n in arange(1, 100001, 1)].
";
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("main.ebo");
    let run = |code: &str| outcome(&file, &format!("{NAMES}{functions}\n{code}.\n"));
    let calls = [
        ("max([steps(n, 0) for n in arange(1, 100000, 1)])", "350"),
        (
            "sum([sum([s::id for s in rows if s::at == r::at]) for r in rows])",
            "2699100000",
        ),
        // The items stay in order.
        ("(xs[0], xs[77777], xs[99999])", "(1, 77778, 100000)"),
        ("[r for r in rows if steps(r::id + 1, 0) == 0][0]::id", "0"),
    ];
    for (call, expected) in calls {
        assert_eq!(run(call).trim(), format!("result = {expected}"), "{call}");
    }
    let shared = "
{ format } = std::text.
near(r) = count([1 for s in rows if s::at == r::at & steps(s::id + 1, 0) >= 0]).
grown(xs, n) = if(n == 0, xs, grown(concat(xs, [(n: n, first: xs[0])]), n - 1)).";
    let made = [
        (
            "[(row: r, at: r::at, near: near(r), text: format(\"n\", r::id)) for r in rows][2999]",
            "(at: (4, \"x\"), near: 600, row: (at: (4, \"x\"), id: 2999), text: \"n2999\")",
        ),
        (
            "[grown([r], 100) for r in rows][7][100]",
            "(first: (at: (2, \"x\"), id: 7), n: 1)",
        ),
        (
            "sum([count([(r, s, [s::at]) for s in rows if s::id < r::id]) for r in rows])",
            "4498500",
        ),
    ];
    for (call, expected) in made {
        let found = run(&format!("{shared}\n{call}"));
        assert_eq!(found.trim(), format!("result = {expected}"), "{call}");
    }
    // Threads write and read JSON.
    let json = "
{ parseJson, toJson } = std::json.
read(texts) = [parseJson(t)::a for t in texts].
written() = [toJson((id: rows[r - 3000 * floor(r / 3000)]::id, w: [1.5, \"q\"])) for r in arange(0, 60000, 1)].
sum_of() = sum(read([toJson((a: r::id, b: [r::id])) for r in rows])).
last() = parseJson(written()[59999])::id.";
    for (call, expected) in [("sum_of()", "4498500"), ("last()", "2999")] {
        let found = run(&format!("{json}\n{call}"));
        assert_eq!(found.trim(), format!("result = {expected}"), "{call}");
    }
    let late = run("[floor(steps(n, 0) / (n - 90000)) for n in arange(1, 100000, 1)]");
    assert!(late.contains("[K002]"), "{late}");
    let many = "count([1 for a in arange(0, 6000, 1) for b in arange(0, 3000, 1) if b == a])";
    assert!(run(many).contains("generator budget exceeded"));
}

#[test]
fn floating_numbers() {
    let functions = "
{ Float64, Float32 } = std::types.
add(x, i, n) = if(i == n, x, add(x + Float64(i) * 0.5 - x / 7, i + 1, n)).
half(x: Float64): Float64 = x / 2.
narrow(i) = Float32(i) / Float32(7) * -Float32(i).
kind(i) = (less: Float64(i) < 3, same: Float64(i) == i, wide: Float64(narrow(i)), of: +Float64(i)).
item(xs, i) = xs[i] * 2 + i.
inv(i) = Float64(1) / i.";
    let calls = [
        "add(Float64(0), 0, 3000)",
        "half(half(Float64(9)))",
        "[kind(i) for i in [0, 2, 3, 100]]",
        "item([Float64(1.5), Float64(-2)], 1)",
        "item([Float32(1.5)], 0)",
        "item([1, 2], 1)",
        "narrow(123456789)",
        "inv(0)",
        "Float32(1) + Float64(1)",
        "half(Float64(179000000000000000000000000000.0)) * Float64(100)",
    ];
    same(functions, "half(add(Float64(1), 0, 3)) < 3", &calls);
}

#[test]
fn functions_as_values() {
    let functions = "
sq(x) = x * x.
half(x) = x / 2.
add(a, b) = a + b.
twice(f, x) = f(f(x)).
fold(f, xs, i, acc) = if(i == count(xs), acc, fold(f, xs, i + 1, f(acc, xs[i]))).
both(f, g, x) = f(x) + g(x).
swap(f, g, n, x) = if(n == 0, f(x), swap(g, f, n - 1, x + 1)).
keep(f, x) = (f: f, y: f(x)).
use(r, x) = r::f(x) + r::y.
pick(n) = if(n == 0, sq, half).
is_sq(f) = f == sq.
steps(f, n) = { g(s, i) = f(s) + i. iterate(1, n, g) }.";
    let often = "twice(sq, 2) + fold(add, [1, 2], 0, 0) + both(sq, half, 4)
        + swap(sq, half, 3, 3) + use(keep(sq, 2), 3)";
    let calls = [
        "[twice(f, x) for f in [sq, half] for x in [0, -3, 5, 2.5]]",
        "fold(add, arange(0, 1000, 1), 0, 0)",
        "fold(add, [9223372036854775807, 1], 0, 0)",
        "[swap(sq, half, n, 6) for n in [0, 1, 2, 7]]",
        "both(half, sq, 3)",
        "[use(keep(f, 4), 5) for f in [sq, half]]",
        "[pick(n)(6) for n in [0, 1]]",
        "[is_sq(f) for f in [sq, half]]",
        "twice(add, 1)",
        "twice(3, 1)",
        "twice(sq, \"a\")",
        "twice(x => x + 1, 5)",
        "steps(half, 4)",
        "keep(sq, 3)::y",
    ];
    same(functions, often, &calls);
}

#[test]
fn functions_that_change_between_calls() {
    let functions = "
inc(x) = x + 1.
dec(x) = x - 1.
run(f, n, x) = if(n == 0, x, run(f, n - 1, f(x))).
turn(n, x) = run(if(n == 2 * floor(n / 2), inc, dec), 3, x).
nested(n) = { a = n * 2. g(x) = x + a. run(g, 2, n) }.";
    let calls = [
        "[run(f, 5, 10) for f in [inc, dec, inc]]",
        "[turn(n, 10) for n in [0, 1, 2, 3]]",
        "[nested(n) for n in arange(0, 5, 1)]",
        "sum([nested(n) for n in arange(0, 3000, 1)])",
        "sum([{ a = n * 2. run(x => x + a, 2, n) } for n in arange(0, 3000, 1)])",
    ];
    same(functions, "run(inc, 3, 1) + turn(3, 1) + nested(2)", &calls);
}

#[test]
fn functions_with_names_around_them() {
    let functions = "
twice(f, x) = f(f(x)).
run(f, n, x) = if(n == 0, x, run(f, n - 1, f(x))).
fold(f, xs, i, acc) = if(i == count(xs), acc, fold(f, xs, i + 1, f(acc, xs[i]))).
plus(n, x) = twice(y => y + n, x).
line(a, b, x) = { m = a * 2. f(y) = y * m + b. run(f, 3, x) }.
deep(a, x) = twice(y => twice(z => z + y + a, a), x).
wrap(f, n, x) = if(n == 0, f(x), wrap(f, n - 1, twice(y => f(y) + n, x))).
swap(f, g, n, x) = if(n == 0, f(x) * 100 + g(x), swap(g, y => y + n, n - 1, x)).
grow(f, n, x) = if(n == 0, f(x), grow(y => f(y) + n, n - 1, x)).
parity(n, k) = {
    even(i) = if(i <= 0, k, odd(i - 1)).
    odd(i) = if(i <= 0, -k, even(i - 1)).
    even(n)
}.
texts(s, n) = { f(acc, i) = concat(acc, s). fold(f, arange(0, n, 1), 0, \"\") }.
lists(a, n) = { xs = [a, a + 1]. f(acc, i) = [acc[1], xs[0] + i]. fold(f, arange(0, n, 1), 0, xs) }.
state(a, n) = { f(s, i) = s + i * a. iterate(a, n, f) }.
unused(a, x) = { bad = a[0]. f(y) = if(y > 1000000000, bad, y + a). twice(f, x) }.";
    let often = "plus(1, 2) + line(1, 2, 3) + deep(1, 2) + parity(5, 2) + state(2, 3)
        + lists(1, 2)[0] + wrap(y => y + 1, 2, 3) + swap(y => y, y => y + 1, 3, 1)";
    let calls = [
        "[plus(n, x) for n in [1, 2.5, -3] for x in [0, 7]]",
        "plus(\"b\", \"a\")",
        "[line(a, b, 5) for a in [0, 1, -2] for b in [3, 0.5]]",
        "[deep(a, x) for a in [1, 2] for x in [3, 4]]",
        "[wrap(y => y * k, 3, 2) for k in [1, 2, 3]]",
        "[swap(y => y * 2, y => y * 3, n, 5) for n in [0, 1, 2, 3, 6]]",
        "grow(y => y, 5, 1)",
        "[parity(n, 3) for n in [0, 1, 6, 9]]",
        "parity(3000, 4)",
        "count([1 for i in arange(0, 3000, 1) if texts(\"ab\", 3) == \"ababab\"])",
        "texts(\"ab\", 5)",
        "[lists(a, n) for a in [1, 2] for n in [0, 1, 5]]",
        "lists(3, 100000)",
        "[state(a, 10) for a in [1, 2.5]]",
        "unused(3, 4)",
        "plus(9223372036854775807, 1)",
        "plus([1], 1)",
        "sum([{ a = i * 2. run(x => x + a, 3, i) } for i in arange(0, 5000, 1)])",
        "sum([{ a = i * 2. f(x) = if(x == 0, a, f(x - 1)). f(3) } for i in arange(0, 5000, 1)])",
        "sum([{ f(acc, x) = acc + x * i. fold(f, [1, 2, 3], 0, 0) } for i in arange(0, 5000, 1)])",
        "[f(1) for f in [x => x + k for k in [1, 2, 3]]]",
    ];
    same(functions, often, &calls);
}

#[test]
fn functions_that_the_evaluator_made() {
    let functions = "
run(f, n, x) = if(n == 0, x, run(f, n - 1, f(x))).
both(f, g, x) = f(x) * 10 + g(x).
fold(f, xs, i, acc) = if(i == count(xs), acc, fold(f, xs, i + 1, f(acc, xs[i]))).
adder(n) = x => x + n.
chain(f, n) = x => f(f(x)) + n.
lazy(n) = { m = n * 3. x => if(x > 5, x + m, x) }.
table(k) = [adder(k), chain(adder(k), 1), lazy(k)].
use(fs, x) = [run(f, 2, x) for f in fs].
each(f, n) = sum([f(i) for i in arange(0, n, 1)]).
total(xs, k) = { add(acc, x) = acc + x * k. fold(add, xs, 0, 0) }.";
    let often = "run(adder(2), 3, 1) + both(adder(1), chain(adder(2), 3), 4) + run(lazy(1), 3, 2)
        + use(table(2), 1)[0] + each(adder(3), 2) + total([1, 2], 3)";
    let calls = [
        "[run(adder(n), 3, x) for n in [1, 2.5, -4] for x in [0, 9]]",
        "[run(f, 3, 1) for f in table(7)]",
        "both(adder(1), adder(2), 5)",
        "both(chain(adder(1), 2), adder(\"a\"), 5)",
        "both(adder(1), chain(chain(adder(1), 2), 3), 5)",
        "[run(lazy(n), 4, x) for n in [1, 2] for x in [1, 6]]",
        "use(table(3), 6)",
        "each(adder(2), 100000)",
        "each(chain(adder(0.5), 1), 100)",
        "total(arange(0, 100000, 1), 2)",
        "total([\"a\"], 2)",
        "run(adder([1]), 1, 1)",
        "run(adder(1), 100000, 9223372036854775800)",
        "{ fs = [adder(i) for i in arange(0, 3000, 1)]. sum([run(f, 2, 1) for f in fs]) }",
    ];
    same(functions, often, &calls);
}

#[test]
fn mapped_lists() {
    let functions = "
sq(x) = x * x.
inc(x) = x + 1.
pair(x) = [x, x].
own(f, xs) = map(f, xs).
scale(n, xs) = map(x => x * n, xs).
range(f, n) = map(f, arange(0, n, 1)).
nested(xss, n) = map(xs => sum(map(x => x + n, xs)), xss).
inner(xs, ys) = { m = sum(map(sq, ys)). map(x => x + m, xs) }.
again(f, xs, n) = if(n == 0, xs, again(f, map(f, xs), n - 1)).
total(n) = sum(map(i => i * n, arange(0, 3, 1))).";
    let often =
        "sum(own(sq, [i])) + sum(scale(2, [1])) + sum(range(inc, 1)) + count(own(pair, [1]))
        + sum(nested([[1]], 1)) + sum(inner([1], [2])) + sum(again(inc, [1], 1)) + total(2)";
    let calls = [
        "[own(f, [1, 2.5, -3]) for f in [sq, inc, pair]]",
        "own(sq, [])",
        "own(sq, 3)",
        "own(3, [1])",
        "own(sq, [1, \"a\"])",
        "own(x => x > 1, [1, 2])",
        "scale(3, arange(0, 10, 1))",
        "scale(9223372036854775807, [1, 2])",
        "[range(pair, n) for n in [0, 1, 3]]",
        "nested([[1, 2], [], [3]], 10)",
        "inner([1, 2, 3], [4, 5])",
        "again(inc, [1, 2, 3], 1000)",
        "again(pair, [1], 5)",
        "map(sq, [1, 2, 3, 4, 5, 6, 7, 8, \"a\"])",
        "map(x => if(x < 9, x, sum(map(sq, arange(0, x, 1)))), arange(0, 12, 1))",
    ];
    same(functions, often, &calls);
}

#[test]
fn limits_of_mapped_lists() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("main.ebo");
    let functions = "
sq(x) = x * x.
pair(x) = [x, x].
range(f, n) = map(f, arange(0, n, 1)).
total(n) = sum(map(i => i * n, arange(0, 3, 1))).";
    let run = |call: &str| outcome(&file, &format!("{NAMES}{functions}\nresult = {call}.\n"));
    for (call, answer) in [
        ("count(range(sq, 1048576))", "1048576"),
        ("count(range(pair, 524288))", "524288"),
        ("count(map(total, arange(0, 262144, 1)))", "262144"),
        (
            "[count(range(sq, 500000)), count(range(pair, 500000))]",
            "[500000, 500000]",
        ),
    ] {
        assert_eq!(run(call), format!("result = {answer}\n"), "{call}");
    }
    for (call, problem) in [
        ("count(range(sq, 1048577))", "call budget exceeded"),
        ("count(range(pair, 524289))", "element budget"),
        (
            "count(map(total, arange(0, 262145, 1)))",
            "call budget exceeded",
        ),
        (
            "[count(range(sq, 600000)), count(range(sq, 500000))]",
            "call budget exceeded",
        ),
    ] {
        let report = run(call);
        assert!(report.contains(problem), "{call}: {report}");
    }
}

#[test]
fn functions_that_are_chosen() {
    let functions = "
sq(x) = x * x.
inc(x) = x + 1.
one(c, x) = { g = if(c, sq, inc). g(x) }.
direct(c, x) = if(c, sq, inc)(x).
near(c, n, x) = { g = if(c, y => y + n, y => y * n). g(g(x)) }.
pick(n) = if(n == 0, sq, if(n == 1, inc, x => x - n)).
adder(n) = x => x + n.
deep(n, k) = { m = n * 2. if(k == 0, x => x + m, x => adder(m)(x) + adder(k)(x)) }.
mapped(c, xs) = map(if(c, sq, x => x - 1), xs).
walk(c, n) = { up(s, i) = s + i. down(s, i) = s - i. iterate(0, n, if(c, up, down)) }.
both(c, d, x) = pick(if(c, 0, 1))(pick(if(d, 1, 2))(x)).
make(c, n) = if(c, sq, y => y + n).
loop(f, n, x) = if(n == 0, x, loop(if(x > 100, y => y - 90, f), n - 1, f(x))).";
    let often = "one(i == 1, 2) + direct(i == 1, 3) + near(i == 1, 2, 3) + pick(i)(2) + adder(1)(i)
        + deep(i, 1)(2) + mapped(i == 0, [1])[0] + walk(i == 0, 3) + both(i == 0, i == 1, 2) + loop(inc, 2, 1)";
    let calls = [
        "[one(c, x) for c in [1 == 1, 1 == 2] for x in [0, 3, 2.5]]",
        "[direct(c, x) for c in [1 == 1, 1 == 2] for x in [0, 3, 9223372036854775807]]",
        "[near(c, n, x) for c in [1 == 1, 1 == 2] for n in [3, 0.5] for x in [1, 7]]",
        "[pick(n)(10) for n in [0, 1, 2, 5]]",
        "[adder(n)(10) for n in [0, 1.5, -2]]",
        "[deep(n, k)(10) for n in [1, 2] for k in [0, 1, 2]]",
        "[mapped(c, [1, 2, 3]) for c in [1 == 1, 1 == 2]]",
        "[walk(c, 10) for c in [1 == 1, 1 == 2]]",
        "[both(c, d, 4) for c in [1 == 1, 1 == 2] for d in [1 == 1, 1 == 2]]",
        "[make(c, 5)(3) for c in [1 == 1, 1 == 2]]",
        "make(1 == 2, \"a\")(3)",
        "make(3, 1)(3)",
        "[loop(inc, n, 98) for n in [0, 3, 10, 50]]",
        "one(1 == 1, \"a\")",
        "one(1, 2)",
        "sum([near(i > 5, i, 2) for i in arange(0, 3000, 1)])",
        "sum([deep(i, 1)(i) for i in arange(0, 3000, 1)])",
    ];
    same(functions, often, &calls);
}

#[test]
fn functions_in_lists_and_records() {
    let functions = "
sq(x) = x * x.
inc(x) = x + 1.
add(a, b) = a + b.
ops = [sq, inc, x => x * 3].
at(fs, i, x) = fs[i](x).
all(fs, x) = [f(x) for f in fs].
total(fs, x) = sum([f(x) for f in fs]).
steps(n) = [x => x + n, x => x * n, sq].
use(n, i, x) = { fs = steps(n). fs[i](x) }.
rec(n) = (go: x => x - n, name: n, more: [inc, x => x + n]).
field(r, x) = r::go(x) + r::more[1](x) + r::name.
own(n, x) = field(rec(n), x).
chain(fs, i, x) = if(i == count(fs), x, chain(fs, i + 1, fs[i](x))).
table(i, x) = ops[i](x).
nest(n) = { f(x) = x + n. g(x) = f(x) * 2. [f, g, x => g(f(x))] }.
over(fs, xs) = [map(f, xs) for f in fs].
folded(fs, n) = iterate(n, 5, fs[0]).
keep(f, n) = if(n == 0, [f], keep(x => x + n, n - 1)).
wide(a, b) = [x => x + a[0], x => count(b) + x, x => [x, a, b]].";
    let often = "use(2, i - 3 * floor(i / 3), 3) + own(2, i) + total([sq, inc], i) + chain(steps(1), 0, 2) + table(i - 3 * floor(i / 3), 2)
        + total(nest(1), i) + count(over([sq], [1])) + folded([add], 1) + at(keep(sq, 1), 0, 1) + count(all(wide([1], [2]), 1))";
    let calls = [
        "[at(ops, i, x) for i in [0, 1, 2] for x in [4, 0.5]]",
        "all(ops, 5)",
        "at(ops, 7, 1)",
        "at([1, 2], 0, 1)",
        "at([add], 0, 1)",
        "[use(n, i, 7) for n in [2, 1.5] for i in [0, 1, 2]]",
        "[own(n, 10) for n in [1, 2.5]]",
        "chain(steps(3), 0, 2)",
        "chain([inc, inc, sq, x => x - 1], 0, 1)",
        "[table(i, 6) for i in [0, 1, 2]]",
        "all(nest(3), 4)",
        "over(nest(1), [1, 2])",
        "over([sq, inc], [])",
        "folded([add], 10)",
        "[f(3) for f in keep(sq, 0)]",
        "at(keep(sq, 4), 0, 1)",
        "all(wide([1, 2], \"b\"), 1)",
        "all(wide([1, 2], [3]), 1)",
        "sum([use(i, 1, i) for i in arange(0, 3000, 1)])",
        "sum([total(nest(i), 2) for i in arange(0, 3000, 1)])",
        "{ fs = [x => x + i for i in arange(0, 3000, 1)]. sum([f(2) for f in fs]) }",
        "{ f = own(1, 1). rec(4)::go(f) }",
    ];
    same(functions, often, &calls);
}

#[test]
fn loops_that_return_lists_and_maps() {
    let functions = "
...std::collections.
{ toJson } = std::json.
fill(m, i, n) = if(i == n, m, fill(put(m, i * 7 - 100, i), i + 1, n)).
named(m, i, n) = if(i == n, m, named(put(m, concat(\"k\", toJson(i)), i), i + 1, n)).
thin(m, i) = if(i == 0, m, thin(drop(m, i * 14 - 100), i - 1)).
pair(xs, i, n) = if(i == n, xs, pair([i, xs[0]], i + 1, n)).
last(xs, i) = if(i > 5, xs, concat(xs, [i])).
grow(xs, i, n) = if(i == n, last(xs, i), grow(last(xs, i), i + 1, n)).
other(xs, i) = if(i == 0, xs, turn([i, xs[0]], i - 1)).
turn(xs, i) = if(i == 0, [xs], other([i, xs[1]], i - 1)).";
    let often = "count(entries(fill(emptyMap(), 0, 5))) + count(entries(named(emptyMap(), 0, 5)))
        + count(entries(thin(fill(emptyMap(), 0, 9), 3))) + count(pair([1], 0, 5)) + count(grow([], 0, 9)) + count(other([1, 2], 4))";
    let calls = [
        "entries(fill(emptyMap(), 0, 60))",
        "entries(named(emptyMap(), 0, 60))",
        "entries(thin(fill(emptyMap(), 0, 60), 25))",
        "count(entries(thin(fill(emptyMap(), 0, 5000), 1000)))",
        "get(fill(emptyMap(), 0, 5000), 600)",
        "fill(emptyMap(), 0, 20) == fill(fill(emptyMap(), 0, 10), 10, 20)",
        "fill(1, 0, 3)",
        "pair([1], 0, 5000)",
        "pair(1, 0, 5000)",
        "grow([\"a\"], 0, 40)",
        "[other([1, 2], n) for n in [0, 1, 2, 3, 3000]]",
    ];
    same(functions, often, &calls);
}
