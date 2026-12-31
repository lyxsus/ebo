//! Portable values crossing the local plan's worker boundary.
use super::*;
use crate::program::decode;

const LIMIT: usize = 1 << 20;

// Compare compact byte lengths and provide small witnesses under --nocapture.
fn check_size(value: &Json, size: usize) {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(value).unwrap();
    assert_eq!(bytes.len(), size);
    println!("compact {size} {:x}", Sha256::digest(&bytes));
}

fn round_trip(expected: Json, size: usize) {
    check_size(&expected, size);
    let packed = Wire::pack(decode(expected.clone()).unwrap());
    if size > LIMIT {
        assert_eq!(
            packed.err().unwrap(),
            "binding exceeds 1 MiB transfer limit"
        );
        return;
    }
    let wire = packed.unwrap();
    let Wire::Portable(json) = &wire else {
        panic!("wrong transfer path")
    };
    let bytes = serde_json::to_vec(json).unwrap();
    assert_eq!(bytes.len(), size);
    assert!(serde_json::from_slice::<Json>(&bytes).unwrap() == expected);
    assert!(encode(wire.value().unwrap()).unwrap() == expected);
}

#[test]
fn compact_bytes_include_escapes_and_containers() {
    round_trip(json!(true), 4);
    round_trip(json!(false), 5);
    round_trip(json!([i64::MIN, i64::MAX]), 42);
    assert!(decode(json!(1.0)).is_err());
    for size in [LIMIT - 1, LIMIT, LIMIT + 1] {
        // Two UTF-8 bytes, three two-byte escapes and one six-byte escape.
        let text = |overhead: usize| format!("é\n\"\\\0{}", "x".repeat(size - 14 - overhead));
        round_trip(json!(text(2)), size);
        round_trip(json!([true, false, text(15)]), size);
        round_trip(json!({"k":[true,false,text(21)]}), size);
    }
}

#[test]
fn typed_fanout_preserves_the_full_value_and_one_shared_input() {
    let p = plan(
        r#"
        flag = false.
        label = "e\u0301 ☃ \" \\".
        base = (ok: flag, title: label, tag: (iri: "urn:key"), cells: [true, false, [], 9007199254740993]).
        left = [base, base].
        right = (input: base, enabled: true).
        result = (right: right, left: left).
    "#,
    );
    let base = json!({"ok":false,"title":"e\u{301} ☃ \" \\","tag":{"iri":"urn:key"},"cells":[true,false,[],9007199254740993i64]});
    let expected = json!({"left":[base,base],"right":{"input":base,"enabled":true}});
    for n in [1, 2] {
        let run = p.run(n, Policy::Cpu).unwrap();
        assert_eq!(run.value, expected);
        assert_eq!(run.trace.iter().filter(|e| e.name == "base").count(), 1);
        for branch in ["left", "right"] {
            let task = run.plan.iter().find(|t| t.name == branch).unwrap();
            assert_eq!(task.reads, ["base"]);
        }
    }
}

// The final task simply reads payload. A producer refusal must stop here.
fn check_payload(p: &Plan, workers: usize, accepted: bool) -> Result<Run<'_>, String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let reached = AtomicBool::new(false);
    let result = p.checked(workers, Policy::Cpu, &|name| {
        if name == "result" {
            reached.store(true, Ordering::Relaxed);
        }
    }, None);
    assert_eq!(reached.load(Ordering::Relaxed), accepted);
    result
}

#[test]
fn small_source_reaches_the_limit_at_an_intermediate_record() {
    // Reuse one binding in a block, then repeat that block in the record.
    let leaf = "x".repeat(1021);
    let block = json!(vec![&leaf; 32]);
    for size in [LIMIT, LIMIT + 1] {
        let skeleton = json!({"items":vec![&block;31],"ok":true,"tail":""});
        let tail = "y".repeat(size - serde_json::to_vec(&skeleton).unwrap().len());
        let source = format!(
            r#"leaf = "{leaf}".
            block = [{}].
            payload = (items: [{}], ok: true, tail: "{tail}").
            result = payload."#,
            vec!["leaf"; 32].join(","),
            vec!["block"; 31].join(",")
        );
        assert!(source.len() < SOURCE_LIMIT);
        let p = plan(&source);
        let expected = json!({"items":vec![&block;31],"ok":true,"tail":tail});
        check_size(&expected, size);
        assert!(reference(&p.program).unwrap() == expected);
        for n in [1, 2] {
            let result = check_payload(&p, n, size == LIMIT);
            if size == LIMIT {
                assert!(result.unwrap().value == expected);
            } else {
                assert_eq!(
                    result.err().unwrap(),
                    "binding exceeds 1 MiB transfer limit"
                );
            }
        }
    }
}

#[test]
fn nested_nonportable_values_do_not_turn_into_strings_or_rounded_numbers() {
    for (expression, reason) in [
        ("(items: [1 / 2])", "expected signed integer"),
        ("(items: [9223372036854775808])", "expected signed integer"),
        ("(items: [-9223372036854775809])", "needs more digits"),
        ("(items: [<urn:key>])", "nonportable application result"),
        (
            "(items: [graph { <urn:s> <urn:p> <urn:o>. }])",
            "nonportable application result",
        ),
        ("[<urn:key>, true]", "expected only IRIs on the axis"),
        ("[true, <urn:key>]", "nonportable application result"),
    ] {
        let p = plan(&format!("payload = {expression}. result = payload."));
        let error = check_payload(&p, 2, false).err().unwrap();
        assert!(error.contains(reason), "{expression}: {error}");
    }
    for source in [
        "result = (f: x => x).",
        "result = (data: load(\"local.ttl\")).",
    ] {
        assert!(
            Plan::compile("local.ebo", source, "result").is_err(),
            "{source}"
        );
    }
}

#[test]
fn serial_diagnostic_wins_even_when_a_different_task_fails_first() {
    let source = "left = 1 / 0.\nright = 2 / 0.\nresult = left + right.";
    let mut p = plan(source);
    let expected = reference(&p.program).unwrap_err();
    assert_eq!(
        expected,
        "local.ebo:1:8 [K002] division requires a nonzero denominator"
    );
    // Keep the source and dependency graph fixed. Put the independent
    // right task first to force a conflicting error even with one worker.
    assert_eq!(p.tasks[0].name, "left");
    assert_eq!(p.tasks[1].name, "right");
    p.tasks.swap(0, 1);
    let raw = execute(
        p.tasks(),
        "local.ebo",
        source,
        1,
        Policy::Cpu,
        &|_| {},
        BTreeMap::new(),
        None,
    )
    .err()
    .unwrap();
    assert_eq!(
        raw,
        "local.ebo:2:9 [K002] division requires a nonzero denominator"
    );
    for n in [1, 2] {
        assert_eq!(p.run(n, Policy::Cpu).err().unwrap(), expected);
    }
}

#[test]
fn a_worker_copy_must_not_reclassify_conclusions_as_assertions() {
    use crate::program::Value;
    let source = r#":: = <urn:t:>.
        s = snapshot(graph { a p b. }).
        t = theory([rule([[?x,p,?y]],[?x,q,?y])]).
        result = conclusions(derive(s,t))."#;
    assert!(Plan::compile("local.ebo", source, "result").is_err());
    let p = plan::link("local.ebo", source).unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut report = Engine::new(&p, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    let Value::Graph(data) = report.values.pop().unwrap().1 else {
        panic!("expected a graph")
    };
    let (asserted, inputs) = data.stated();
    assert!(asserted.is_none());
    assert_eq!(inputs.len(), 1);
    assert!(
        data.dataset
            .default_graph()
            .triples()
            .any(|t| t.predicate.as_str() == "urn:t:q")
    );
    let snapshot = crate::view::View::new(
        data.clone(),
        crate::reason::Regime::None,
        oxrdf::GraphName::DefaultGraph,
        BTreeSet::new(),
    )
    .unwrap();
    for v in [Value::Graph(data), Value::Snapshot(snapshot.into())] {
        assert_eq!(
            Wire::pack(v).err().as_deref(),
            Some("parallel graph requires unmodified literal data")
        );
    }
}
