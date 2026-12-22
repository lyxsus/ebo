//! Run the snippets exactly as a reader copies them, outside the checkout.
mod common;
use common::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn language_guides_execute_their_claims_from_clean_directories() {
    let bo = "https://example.org/bo";
    let orgs = ["federation", "school", "university"].map(|k| format!("https://example.org/{k}"));
    for (guide, examples) in [
        (
            include_str!("../../../docs/packages.md"),
            vec![
                json!({"/result": 14}),
                json!({"/result": 14}),
                json!({"/local/keys": [[bo]], "/external/keys": [[bo]]}),
            ],
        ),
        (
            include_str!("../../../docs/structures.md"),
            vec![
                json!({"/result": 25, "/answer": 50}),
                json!({"/results": [8, 8, 8]}),
                json!({"/values": [7, 12]}),
            ],
        ),
        (
            include_str!("../../../docs/paths.md"),
            vec![
                json!({"/contact": "No email", "/offices/values/0/city/values": ["Tbilisi"],
                "/offices/values/1/city/values": ["Paris"]}),
                json!({"/tagList": ["a","b","a"]}),
                json!({"/any": true, "/done": false, "/seen": ["Paris"],
                   "/howMany/status": "unknown", "/only/status":"unknown"}),
                json!({"/a/keys":orgs,"/b/keys":orgs,"/c/keys":orgs,
                   "/islandPath/keys":["https://example.org/island"]}),
            ],
        ),
        (
            include_str!("../../../docs/keyed-features.md"),
            vec![
                json!({"/A/preview": [true,false], "/pay": 5000.0}),
                json!({"/observed/preview":[true,true,true,false],
                   "/prepared/preview":[30.0,0.0,40.0,0.0], "/retained/preview":[30.0,0.0]}),
                json!({"/income":10000.0}),
            ],
        ),
    ] {
        let mut blocks = guide.split("```ebo\n").skip(1);
        for expected in examples {
            let (src, _) = blocks.next().unwrap().split_once("```").unwrap();
            let dir = tempdir().unwrap();
            let file = put(dir.path(), "demo.ebo", src);
            let out = report(
                dir.path(),
                &file,
                &["run", "--checked", "--offline", "--json"],
            );
            for (pointer, value) in expected.as_object().unwrap() {
                assert_eq!(
                    out["values"].pointer(pointer),
                    Some(value),
                    "{pointer} in {src}"
                );
            }
            let formatted = success(invoke(dir.path(), &file, &["fmt"]));
            let again = put(dir.path(), "formatted.ebo", &formatted);
            success(invoke(dir.path(), &again, &["fmt", "--check"]));
        }
        assert_eq!(
            blocks.next(),
            None,
            "new guide example needs an expected result"
        );
    }
}
#[test]
fn the_people_module_exposes_only_the_two_assertions_to_extract() {
    let dir = tempdir().unwrap();
    let file = example("scopes/people.ebo");
    failure(invoke(dir.path(), &file, &["data", "export"]), "S001");
    let out = invoke(
        dir.path(),
        &file,
        &["data", "extract", "--format", "ntriples"],
    );
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("extracted static RDF only"));
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 2);
    for (subject, class) in [("bo", "Researcher"), ("ada", "Reviewer")] {
        assert!(text.lines().any(|line| {
            line.starts_with(&format!("<https://example.org/{subject}> "))
                && line.ends_with(&format!("<https://example.org/{class}> ."))
        }));
    }
}
#[test]
fn one_source_two_instances_preserve_graph_selection_and_origins() {
    let t = tempdir().unwrap();
    let d = t.path();
    put(
        d,
        "people.ebo",
        r#"...std::rdf::prelude.
:: = <urn:d:>.
bo: Researcher { office _:lab }.
graph campus { _:lab label "East". }.
graph empty {}.
pub hypothesis = graph { ada: Researcher. }.
pub find() = match(self, pattern(?person) { ?person: Researcher. }).
"#,
    );
    put(d, "facade.ebo", r#"pub {find} = src::people."#);
    let file = put(
        d,
        "main.ebo",
        r#"...std::rdf::prelude.
...std::prelude.
:: = <urn:d:>.
p = src::people.
same = src::"./people.ebo".
second = instantiate(p).
first = dataset(p).
both = dataset(...p, ...second, ...same).
labs = selectGraph(both, ::campus).
cohort = graph { ...labs. }.
ids = match(both, pattern(?person){ ?person: Researcher. }).
via = src::facade::find().
why(ids,person: ::bo).
"#,
    );
    let r = report(d, &file, &["run", "--json", "--checked"]);
    let v = &r["values"];
    assert_eq!(v["p"]["instance"], v["same"]["instance"]);
    assert_ne!(v["p"]["instance"], v["second"]["instance"]);
    for (name, n, b) in [
        ("first", 3, 1),
        ("both", 5, 2),
        ("labs", 2, 2),
        ("cohort", 2, 2),
    ] {
        assert_eq!(v[name]["triples"], n);
        assert_eq!(v[name]["blank_nodes"], b);
    }
    assert_eq!(v["ids"], v["via"]);
    assert_eq!(v["ids"]["keys"], json!([["urn:d:bo"]]));
    assert_eq!(v["ids"]["witness_count"], 1);
    let step = &r["observations"][0]["witnesses"][0][0]["derivations"][0]["steps"][0];
    let sources = step["origins"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["ranges"], sources[1]["ranges"]);
    assert_ne!(sources[0]["source"], sources[1]["source"]);
    let file = put(
        d,
        "bad.ebo",
        "...std::rdf::prelude. a = graph { ...src::people. }.",
    );
    failure(
        invoke(d, &file, &["run"]),
        "graph spread would lose named graphs",
    );
}
