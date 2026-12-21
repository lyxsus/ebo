mod common;
use common::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn binder_and_capture_roundtrips_through_two_processes() {
    let d = tempdir().unwrap();
    let dir = d.path();
    let out = report(
        dir,
        &example("math/binders.rdfx"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(out["observations"], json!([true]));
    assert_eq!(out["values"]["restored"]["free"], json!(["?y"]));
    let program = example("math/exchange.rdfx");
    let encoded = success(invoke(dir, &program, &["exchange", "emit", "received"]));
    let wire = put(dir, "copy.rdfx", &encoded);
    let inspect = report(dir, &wire, &["exchange", "inspect"]);
    assert_eq!(inspect["captures"], json!({"scale":"3"}));
    assert!(inspect.get("result").is_none());
    let called = report(dir, &wire, &["exchange", "invoke", "7"]);
    assert_eq!(called["result"], "22");
    let poisoned = put(
        dir,
        "bad.rdfx",
        &encoded.replace("urn:rdfx:capability:exact", "urn:other"),
    );
    failure(
        invoke(dir, &poisoned, &["exchange", "invoke", "7"]),
        "capability",
    );
}

#[test]
fn incremental_example_matches_old_projection_and_only_refreshes_one_proof() {
    let d = tempdir().unwrap();
    let dir = d.path();
    let out = report(
        dir,
        &example("queries/live.rdfx"),
        &["run", "--checked", "--json"],
    );
    let old = report(
        dir,
        &example("queries/what-if.rdfx"),
        &["run", "--checked", "--json"],
    );
    for name in ["before", "middle", "after"] {
        assert_eq!(out["values"][name]["keys"], old["values"][name]["keys"]);
        assert_eq!(
            out["values"][name]["witnesses"],
            old["values"][name]["witness_count"]
        );
    }
    let v = &out["values"];
    assert_eq!(v["before"]["evidenceChanged"], json!([]));
    assert_eq!(v["middle"]["evidenceChanged"], v["after"]["removed"]);
    assert_eq!(v["after"]["counts"][0]["count"], 1);
    assert_eq!(v["restored"]["counts"], v["before"]["counts"]);
    assert_eq!(
        out["observations"][0]["witnesses"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(v["verified"], json!([true, true, true, true]));
}

#[test]
fn changed_graph_does_not_invalidate_another_named_selection() {
    let d = tempdir().unwrap();
    let dir = d.path();
    let source = put(
        dir,
        "data.rdfx",
        ":: = <urn:r:>. graph left {s p a.}. graph right {s p b.}.",
    );
    let q = put(
        dir,
        "query.rdfx",
        ":: = <urn:r:>. keys=pattern(?x){s p ?x.}.",
    );
    let extra = put(dir, "extra.rdfx", ":: = <urn:r:>. s p c.");
    let base = report(dir, &source, &["store", "init", "ledger"]);
    let id = base["id"].as_str().unwrap();
    let next = report(
        dir,
        &extra,
        &[
            "store",
            "apply",
            "ledger",
            id,
            "insert",
            "--graph",
            "urn:r:left",
            "--add",
        ],
    );
    assert_eq!(next["triples"], 3);
    failure(
        invoke(
            dir,
            &extra,
            &["store", "apply", "ledger", id, "stale", "--add"],
        ),
        "J003",
    );
    for (graph, keys) in [("urn:r:left", 2), ("urn:r:right", 1)] {
        let report = report(
            dir,
            std::path::Path::new(graph),
            &[
                "store",
                "watch",
                "ledger",
                q.to_str().unwrap(),
                "keys",
                "--verify",
                "--graph",
            ],
        );
        let update = &report["revisions"][1]["watch"];
        assert_eq!(update["keys"].as_array().unwrap().len(), keys);
        assert_eq!(update["evidenceChanged"], json!([]));
    }
}
