mod common;
use common::*;
use serde_json::{Value, json};
use std::process::Command;
use tempfile::tempdir;

#[test]
fn discovered_policy_is_an_executable_checked_value() {
    let file = example("compiler/execute.rdfx");
    let values = &report(
        file.parent().unwrap(),
        &file,
        &["run", "--checked", "--json"],
    )["values"];
    assert_eq!(values["same"], true);
    assert_eq!(values["before"], 2);
    assert_eq!(values["after"], 1);
    assert_eq!(values["checks"], json!(vec![true; 5]));
    assert_eq!(values["accepted"]["answer"], "accepted");
    assert_eq!(values["shortfall"]["answer"], "count ?w 1/2");
    assert_eq!(values["excluded"]["answer"], "excluded by colleague");
    assert_eq!(values["drift"]["reason"], "fixed assertions changed");
    assert_eq!(values["bounded"]["status"], "fallback");
    let out: Value = serde_json::from_str(&success(
        Command::new(env!("CARGO_BIN_EXE_rdfx"))
            .args(["plan", "replay"])
            .arg(&file)
            .args(["decide", "ctx"])
            .arg(example("compiler/delivery.json"))
            .output()
            .unwrap(),
    ))
    .unwrap();
    assert_eq!(out["result"], values["accepted"]);
    for i in [1, 2] {
        assert!(out["trace"][i]["result"]["rejected"].is_string());
    }
    assert_eq!(out["trace"][6]["result"], "ignored");
}

#[test]
fn exact_weighted_execution_requires_nonoverlap_and_positive_mass() {
    let file = example("neural/merge.rdfx");
    let values = &report(
        file.parent().unwrap(),
        &file,
        &["run", "--checked", "--json"],
    )["values"];
    assert_eq!(
        values["merged"]["coordinates"],
        json!([["6", "3"], ["8", "1"]])
    );
    assert_eq!(values["merged"]["answer"], "7/2");
    assert_eq!(values["checks"], json!([true, true]));
    assert_eq!(values["direct"]["status"], "fallback");
    let tmp = tempdir().unwrap();
    let original = std::fs::read_to_string(&file).unwrap();
    for (term, word) in [("[b, 0, 2]", "positive"), ("[c, 1, 2]", "distinct")] {
        let src = original.replace("[b, 2, 2]", term);
        let bad = put(tmp.path(), "bad.rdfx", &src);
        failure(invoke(tmp.path(), &bad, &["run", "--json"]), word);
    }
}

#[test]
fn incomplete_queries_remain_unknown_and_type_errors_are_early() {
    let tmp = tempdir().unwrap();
    let src = r#":: = <urn:test:>.
        s=snapshot(graph {a p b.}).
        pos=pattern(?x){?x p b.}.
        neg=pattern(?x){?x q b.}.
        compiled=compileQuery(s,pos - neg,[a],varying:graph {a q b.}).
        res=execute(compiled,s)."#;
    let file = put(tmp.path(), "incomplete.rdfx", src);
    let result = report(tmp.path(), &file, &["run", "--json"]);
    assert_eq!(
        result["values"]["res"]["answer"]["missing"],
        json!(["urn:test:q"])
    );
    let bad = put(tmp.path(), "bad.rdfx", "res=execute(42, true).");
    let result = invoke(tmp.path(), &bad, &["typecheck"]);
    assert!(!result.status.success());
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(report.contains("requires QueryPlan") && report.contains("requires Snapshot"));
}
