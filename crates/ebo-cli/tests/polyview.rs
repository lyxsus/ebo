//! The claims database in integration/polyview, checked against the RDF engine
//! that ships with Ebo. The two share no storage, join or inference code.
use serde_json::{Value, json};
use std::{fs, process::Command};

const APP: &str = "integration/polyview/main.ebo";
const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDFS: &str = "http://www.w3.org/2000/01/rdf-schema#";

fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.success(), ok, "{args:?}: {err}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}
fn call(name: &str, args: Value) -> Value {
    serde_json::from_str(&run(&["apply", APP, name, &args.to_string()], true)).unwrap()
}
fn triples(rows: &[[String; 3]]) -> String {
    rows.iter()
        .map(|[s, p, o]| {
            let o = if o.starts_with('"') {
                o.clone()
            } else {
                format!("<{o}>")
            };
            format!("<{s}> <{p}> {o} .\n")
        })
        .collect()
}
fn journal(rows: &[[String; 3]]) -> Value {
    json!([{"id": "load", "at": 1, "source": "urn:t:s", "confidence": 90,
        "asserts": rows, "denies": [], "undoes": []}])
}

/// A small graph with cycles, shared objects, literals and a class hierarchy.
fn sample(seed: u64) -> Vec<[String; 3]> {
    let mut x = seed;
    let mut next = |n: u64| {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    let mut rows = vec![];
    for i in 0..6 {
        let up = |k: u64| format!("urn:t:C{k}");
        rows.push([up(i), format!("{RDFS}subClassOf"), up(next(6))]);
    }
    rows.push([
        "urn:t:p0".into(),
        format!("{RDFS}subPropertyOf"),
        "urn:t:p1".into(),
    ]);
    rows.push([
        "urn:t:p1".into(),
        format!("{RDFS}subPropertyOf"),
        "urn:t:p2".into(),
    ]);
    rows.push([
        "urn:t:p2".into(),
        format!("{RDFS}domain"),
        "urn:t:C0".into(),
    ]);
    rows.push(["urn:t:p1".into(), format!("{RDFS}range"), "urn:t:C1".into()]);
    for _ in 0..30 {
        let s = format!("urn:t:n{}", next(9));
        rows.push(match next(6) {
            0 => [s, TYPE.into(), format!("urn:t:C{}", next(6))],
            1 => [s, "urn:t:name".into(), format!("\"é {}\"", next(4))],
            k => [
                s,
                format!("urn:t:p{}", k % 3),
                format!("urn:t:n{}", next(9)),
            ],
        });
    }
    let own = || "urn:t:n0".to_string();
    rows.push([own(), "urn:t:p2".into(), own()]);
    rows.sort();
    rows.dedup();
    rows
}

/// Compare answers inside Ebo, so terms keep their RDF identity. Each pair is
/// a query over the built-in closure of the input and one over our output.
fn agree(given: &str, found: &str, pairs: &[(String, String)]) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("check.ebo");
    let mut source = format!(
        "...std::prelude.
...std::rdf::prelude.
{{ rowRecords }} = std::collections.
answers(view, query) = map(r => r::fields, rowRecords(match(view, query))).
given = snapshot(graph {{ {given} }}, infer: rdfsClosure).
found = snapshot(graph {{ {found} }}).
"
    );
    for (i, (theirs, ours)) in pairs.iter().enumerate() {
        source += &format!(
            "theirs{i} = pattern(?s, ?o) {{ {theirs} }}.
ours{i} = pattern(?s, ?o) {{ {ours} }}.
pub test_{i}() = answers(given, theirs{i}) == answers(found, ours{i}).
"
        );
    }
    fs::write(&program, source).unwrap();
    let out = run(&["test", program.to_str().unwrap()], true);
    let all = format!("{0}/{0}", pairs.len());
    assert!(out.contains(&all), "{out}");
}

#[test]
fn scenarios() {
    let out = run(&["test", "integration/polyview/tests.ebo"], true);
    assert!(out.contains("19/19"), "{out}");
}

#[test]
fn inference_matches_the_builtin_closure() {
    let mut predicates = vec![TYPE.to_string(), "urn:t:name".into()];
    predicates.extend((0..3).map(|k| format!("urn:t:p{k}")));
    for name in ["subClassOf", "subPropertyOf", "domain", "range"] {
        predicates.push(format!("{RDFS}{name}"));
    }
    let pairs: Vec<_> = predicates
        .iter()
        .map(|p| format!("?s <{p}> ?o."))
        .map(|q| (q.clone(), q))
        .collect();
    for seed in 1..=3 {
        let rows = sample(seed);
        let found = call("export", json!([journal(&rows)]));
        let found = found.as_str().unwrap();
        assert!(found.lines().count() > rows.len(), "nothing was inferred");
        // Every output line must be covered by one of the compared predicates.
        for line in found.lines() {
            let p = line.split(['<', '>']).nth(3).unwrap();
            assert!(predicates.iter().any(|q| q == p), "{line}");
        }
        agree(&triples(&rows), found, &pairs);
    }
}

#[test]
fn joins_match_the_builtin_matcher() {
    // Both engines see the same triple patterns, including cycles, a repeated
    // variable and a join through a literal.
    let cases: [&[[&str; 3]]; 5] = [
        &[["?s", "urn:t:p0", "?m"], ["?m", "urn:t:p1", "?o"]],
        &[["?s", "urn:t:p2", "?o"], ["?o", "urn:t:p2", "?s"]],
        &[["?s", "urn:t:p2", "?s"], ["?s", "urn:t:p2", "?o"]],
        &[["?s", "urn:t:name", "?n"], ["?o", "urn:t:name", "?n"]],
        &[
            ["?s", "urn:t:p2", "?m"],
            ["?m", "urn:t:p2", "?o"],
            ["?s", TYPE, "urn:t:C0"],
        ],
    ];
    let mut compared = 0;
    for seed in 1..=2 {
        // Without a schema nothing is inferred, which keeps debug builds quick.
        let mut rows = sample(seed);
        rows.retain(|r| !r[1].starts_with(RDFS));
        let (mut found, mut pairs) = (vec![], vec![]);
        for (i, goals) in cases.iter().enumerate() {
            let term = |t: &str| match t.starts_with('?') {
                true => t.to_string(),
                false => format!("<{t}>"),
            };
            let theirs = goals
                .iter()
                .map(|[s, p, o]| format!("{} {} {}. ", term(s), term(p), term(o)))
                .collect();
            let answers = call("ask", json!([journal(&rows), ["?s", "?o"], goals]));
            for row in answers.as_array().unwrap() {
                let cell = |k: usize| row[k].as_str().unwrap().to_string();
                found.push([cell(0), format!("urn:t:case{i}"), cell(1)]);
            }
            pairs.push((theirs, format!("?s <urn:t:case{i}> ?o.")));
        }
        compared += found.len();
        agree(&triples(&rows), &triples(&found), &pairs);
    }
    assert!(compared > 30, "only {compared} answers compared");
}

#[test]
fn journal_survives_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().to_str().unwrap();
    let submit = |base: usize, event: &str, ok| {
        let id = format!("r{base}");
        let request =
            json!({"id": id, "base": base, "event": serde_json::from_str::<Value>(event).unwrap()});
        run(&["app", "state", APP, store, &request.to_string()], ok)
    };
    let text = include_str!("../../../integration/polyview/orders.jsonl");
    for (i, line) in text.lines().enumerate() {
        submit(i, line, true);
    }
    let n = text.lines().count();
    let refused = submit(n, text.lines().next().unwrap(), false);
    assert!(refused.contains("already in the journal"), "{refused}");
    let view = run(&["app", "state", APP, store], true);
    assert!(view.contains(&format!("\"activities\":{n}")), "{view}");
}
