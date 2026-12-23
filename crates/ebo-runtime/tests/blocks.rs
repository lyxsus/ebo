//! A finished block forgets its variables unless something can still use them.
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn run(text: &str) -> Vec<(String, Value)> {
    let mut deny = |_: &str, _: &str| Err("no imports".to_string());
    let program = Program::link(Source::new("blocks.ebo", text), |_, _| {
        Err("no imports".into())
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let mut engine = Engine::new(&program, &mut deny);
    match engine.run(None) {
        Ok(report) => report.values,
        Err(e) => panic!("{e}"),
    }
}
fn int(values: &[(String, Value)], name: &str) -> i64 {
    match &values.iter().find(|(n, _)| n == name).unwrap().1 {
        Value::Integer(n) => *n,
        other => panic!("{name} is {}", other.kind()),
    }
}

#[test]
fn functions_that_leave_a_block_keep_what_they_use() {
    let v = run("
        ...std::prelude.
        counter(n) = { base = n * 10. inner = { add(x) = base + x. add }. inner }.
        pair(n) = { low = n. get(x) = low + x. (first: get, rest: [get]) }.
        staged(a)(b) = { c = a * b. use(d) = c + d. use }.
        nested(n) = {
            keep = { k = n + 1. f(x) = k * x. f }.
            waste = { junk = [n, n, n]. count(junk) }.
            (f: keep, n: waste)
        }.
        a = counter(4).
        b = counter(5).
        noise = iterate(0, 50, step).
        step(s, i) = { t = counter(i). s + t(1) }.
        p = pair(7).
        q = staged(3).
        r = q(5).
        m = nested(2).
        g = m::f.
        one = a(1). two = b(2).
        three = (p::first)(1) + (p::rest[0])(2).
        four = r(1). five = g(10) + m::n.
    ");
    assert_eq!(int(&v, "one"), 41);
    assert_eq!(int(&v, "two"), 52);
    assert_eq!(int(&v, "three"), 17);
    assert_eq!(int(&v, "four"), 16);
    assert_eq!(int(&v, "five"), 33);
    assert_eq!(int(&v, "noise"), 10 * (49 * 50 / 2) + 50);
}

#[test]
fn an_outer_name_first_used_inside_a_block_survives_it() {
    let v = run("
        ...std::prelude.
        outer = {
            helper = { k = 100. f(x) = k + x. f }.
            use(n) = { h = helper. h(n) }.
            first = use(1).
            noise = { z = [1, 2, 3]. count(z) }.
            first + use(2) + noise
        }.
        later = { s = shared. s(1) }.
        shared = { k = 7. f(x) = k * x. f }.
        again = shared(6).
        module = { pub x = { y = 5. y + 1 }. pub f(n) = x + n. }.
        member = module::f(1) + module::x.
    ");
    assert_eq!(int(&v, "outer"), 206);
    assert_eq!(int(&v, "again"), 42);
    assert_eq!(int(&v, "member"), 13);
}

#[test]
fn a_closure_can_be_carried_through_a_loop() {
    let v = run("
        ...std::prelude.
        identity(x) = x.
        wrap(f, i) = { next(x) = f(x) + i. next }.
        chain = iterate(identity, 12, wrap).
        r = chain(0).
        collected = iterate([], 12, push).
        push(fs, i) = { f(x) = x * i. concat(fs, [f]) }.
        s = (collected[3])(5) + (collected[11])(1).
    ");
    assert_eq!(int(&v, "r"), 66);
    assert_eq!(int(&v, "s"), 26);
}

#[test]
fn arithmetic_deep_in_a_call_chain_is_evaluated() {
    let v = run("
        ...std::prelude.
        sum(n) = n * 100 + n * 10 - n.
        down(k, n) = if(k == 0, sum(n), down(k - 1, n) + 0).
        a = down(200, 3).
    ");
    assert_eq!(int(&v, "a"), 327);
}
