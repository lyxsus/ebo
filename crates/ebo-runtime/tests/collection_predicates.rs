use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected host read {path}")
}

#[test]
fn quantifiers_cover_empty_inputs_and_short_circuit_results() {
    let source = include_str!("../../../integration/collection-predicates/main.ebo");
    let program = Program::link(Source::new("collection-predicates.ebo", source), deny).unwrap();
    let report = Engine::new(&program, &mut deny).run(None).unwrap();
    for (name, expected) in [
        ("emptyAny", false),
        ("emptyAll", true),
        ("emptyOne", false),
        ("shortAny", true),
        ("allTrue", true),
        ("singleMatch", true),
        ("twoMatches", false),
        ("stopAny", true),
        ("stopAll", false),
        ("stopOne", false),
        ("noMatch", false),
        ("laterAny", true),
        ("laterAll", false),
        ("laterOne", false),
        ("twoOpen", true),
        ("skipFailure", false),
        ("pureParity", true),
    ] {
        let value = &report.values.iter().find(|(key, _)| key == name).unwrap().1;
        assert!(
            matches!(value, Value::Bool(actual) if *actual == expected),
            "{name}"
        );
    }
}

#[test]
fn reached_failures_and_invalid_results_are_not_matches() {
    for (call, code) in [
        ("collections::any(test, [-1, 0, 1])", "K002"),
        ("collections::all(test, [1, 0, -1])", "K002"),
        ("collections::one(test, [1, 0, 1])", "K002"),
        ("collections::one(number, [1])", "K001"),
        ("collections::any(curried, [1])", "K001"),
        ("collections::all(42, [])", "N001"),
        ("collections::any(test, 1)", "P001"),
        ("reduce(collections::one(test, [?x, 1, 0]), x:-1)", "K002"),
    ] {
        let source = format!(
            "...std::prelude. collections = std::collections.
            test(x) = if(x == 0, 1 / 0 == 1, x > 0).
            number(x) = x. curried(x)(y) = x == y. result = {call}."
        );
        let program = Program::link(Source::new("failure.ebo", source), deny).unwrap();
        let error = Engine::new(&program, &mut deny)
            .run(None)
            .err()
            .expect(call);
        assert_eq!(error.code, code, "{call}");
    }
}

#[test]
fn observations_resume_in_order_and_stop_at_the_decisive_reply() {
    use ebo_runtime::program::session::{Checkpoint, Reply};
    use serde_json::json;

    for (op, replies, expected) in [
        ("any", [false, true], true),
        ("all", [true, false], false),
        ("one", [true, true], false),
    ] {
        let source = format!(
            r#"...std::prelude.
            collections = std::collections.
            ask(x) = observe("predicate", Bool, x).
            result = collections::{op}(ask, [10, 20, 30])."#
        );
        let program = Program::link(Source::new("pause.ebo", source), deny).unwrap();
        let mut state = Checkpoint::start(&program, &mut deny, "result", op).unwrap();
        for (item, bit) in [10, 20].into_iter().zip(replies) {
            let request = state.pending().unwrap();
            assert_eq!(request.payload, json!(item));
            let reply = Reply {
                id: request.id.clone(),
                value: json!(bit),
            };
            state = state
                .resume(&program, &mut deny, reply, "predicate")
                .unwrap();
        }
        assert_eq!(state.accepted(), 2);
        assert!(state.pending().is_none());
        assert_eq!(state.result(), Some(&json!(expected)));
    }
}

// Resolve the inputs first. This oracle neither builds a residual nor uses
// the runtime's two suffix states. An error wins iff it precedes hit two.
fn concrete_one(xs: &[i32]) -> Result<bool, &'static str> {
    let mut hits = 0;
    for &x in xs {
        if x == 0 {
            return Err("K002");
        }
        if x > 0 {
            hits += 1;
            if hits == 2 {
                return Ok(false);
            }
        }
    }
    Ok(hits == 1)
}

#[test]
fn symbolic_one_matches_every_resolution_through_length_four() {
    use ebo_runtime::exact::{Atom, Number};
    // Each position is false, true, failing, or a distinct open variable.
    // Resolve even variables in skipped tails, but bind only free variables
    // in the kernel, which deliberately rejects unused substitutions.
    let mut cases = 0;
    for len in 0..=4usize {
        let mut source = String::from(
            "...std::prelude. collections = std::collections.
             checkItem(x) = if(x == 0, 1 / 0 == 1, x > 0).\n",
        );
        let mut lists = Vec::new();
        for code in 0..(1usize << (2 * len)) {
            let digits: Vec<_> = (0..len).map(|i| (code >> (2 * i)) & 3).collect();
            let list = digits
                .iter()
                .enumerate()
                .map(|(i, &d)| match d {
                    0 => "-1".to_owned(),
                    1 => "1".to_owned(),
                    2 => "0".to_owned(),
                    _ => format!("?slot{i}"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            source.push_str(&format!(
                "case{code} = collections::one(checkItem, [{list}]).\n"
            ));
            lists.push(digits);
        }
        let program = Program::link(Source::new("oracle.ebo", source), deny).unwrap();
        for (code, digits) in lists.iter().enumerate() {
            let value = Engine::new(&program, &mut deny).select(&format!("case{code}"));
            let slots = digits.iter().filter(|&&d| d == 3).count();
            for mut bits in 0..(1usize << slots) {
                let xs: Vec<i32> = digits
                    .iter()
                    .map(|&d| match d {
                        0 => -1,
                        1 => 1,
                        2 => 0,
                        _ => {
                            let x = if bits & 1 == 0 { -1 } else { 1 };
                            bits >>= 1;
                            x
                        }
                    })
                    .collect();
                let actual = match &value {
                    Err(problem) => Err(problem.code),
                    Ok(Value::Bool(b)) => Ok(*b),
                    Ok(Value::Residual(expr)) => {
                        let free = expr.variables();
                        let bindings = xs
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &x)| {
                                let key = format!("?slot{i}");
                                free.contains(&key)
                                    .then(|| (key, Atom::Num(Number::from_integer(x.into()))))
                            })
                            .collect();
                        expr.reduce(bindings).map_err(|e| e.code()).map(|r| {
                            let Some(Atom::Bool(b)) = r.result.value() else {
                                panic!("non-Boolean reduction for {digits:?} with {xs:?}");
                            };
                            *b
                        })
                    }
                    Ok(other) => panic!("unexpected {}", other.kind()),
                };
                assert_eq!(
                    actual,
                    concrete_one(&xs),
                    "digits {digits:?}, values {xs:?}"
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 781);
}

#[test]
fn resuming_one_reaches_failure_only_without_a_second_hit() {
    use ebo_runtime::program::session::{Checkpoint, Reply};
    use serde_json::json;

    let source = r#"...std::prelude.
        collections = std::collections.
        ask(x) = if(x == 0, 1 / 0 == 1, observe("predicate", Bool, x)).
        result = collections::one(ask, [7, 7, 0])."#;
    let program = Program::link(Source::new("duplicate.ebo", source), deny).unwrap();
    let start = Checkpoint::start(&program, &mut deny, "result", "duplicate").unwrap();
    let answer = |state: &Checkpoint, bit: bool| {
        let request = state.pending().unwrap();
        assert_eq!(request.payload, json!(7));
        let reply = Reply {
            id: request.id.clone(),
            value: json!(bit),
        };
        state.resume(&program, &mut deny, reply, "predicate")
    };
    let once = answer(&start, true).unwrap();
    assert_ne!(start.pending().unwrap().id, once.pending().unwrap().id);
    let twice = answer(&once, true).unwrap();
    assert_eq!(twice.accepted(), 2);
    assert_eq!(twice.result(), Some(&json!(false)));
    let failure = answer(&once, false).err().expect("third item must fail");
    assert!(failure.contains("K002"), "{failure}");
}

#[test]
fn specialization_never_reads_a_guarded_resource() {
    // Under an open guard the evaluator blocks load. Reduction may skip
    // that branch or report K003, but cannot acquire host authority.
    let source = r#"...std::prelude.
        ...std::rdf::prelude.
        collections = std::collections.
        probe(x) = if(x == 0, load("forbidden.ttl") == load("forbidden.ttl"), x > 0).
        pending = collections::one(probe, [1, ?slot, 0]).
        skip = reduce(pending, slot: 1).
        demandRead = reduce(pending, slot: -1)."#;
    let program = Program::link(Source::new("guarded.ebo", source), deny).unwrap();
    let mut reader = deny;
    let mut engine = Engine::new(&program, &mut reader);
    assert!(matches!(engine.select("pending"), Ok(Value::Residual(_))));
    assert!(matches!(engine.select("skip"), Ok(Value::Bool(false))));
    let failure = engine.select("demandRead").err().expect("blocked load");
    assert_eq!(failure.code, "K003");
}
