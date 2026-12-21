mod common;
use common::*;
use serde_json::{Value, json};
use tempfile::tempdir;

fn has_rule(t: &Value, name: &str) -> bool {
    t["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["rule"] == name)
}

#[test]
fn signatures_link_before_graph_reads_and_keep_deferred_checks_visible() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let lib = put(
        dir,
        "types.rdfx",
        r#"
        twice(i: Int): Int = i + i.
        relay(x: IRI): IRI = x.
    "#,
    );
    let article = success(invoke(dir, &lib, &["doc"]));
    assert!(article.contains("twice(i: Int): Int"));
    let bad = put(
        dir,
        "bad.rdfx",
        r#"
        t = import("./types.rdfx").
        g = load("./missing.ttl").
        n = t::twice(arg).
        arg = "5".
    "#,
    );
    let out = invoke(dir, &bad, &["typecheck", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["ok"], false);
    let diag = &result["diagnostics"][0];
    assert_eq!(diag["code"], "T001");
    assert!(
        diag["message"]
            .as_str()
            .unwrap()
            .contains("requires Int, got String")
    );
    assert!(diag["site"].as_str().unwrap().contains("bad.rdfx:4:"));
    let err = failure(invoke(dir, &bad, &["run"]), "T001");
    assert!(!err.contains("missing.ttl"));

    let good = put(
        dir,
        "entry.rdfx",
        r#"
        :: = <urn:ex:>.
        t = import("./types.rdfx").
        ctx = snapshot(load("./missing.ttl")).
        result: at(ctx, Staff) = t::relay(bo).
        answer = t::twice(21).
    "#,
    );
    let result = report(dir, &good, &["typecheck", "--json"]);
    assert_eq!(result["ok"], true);
    assert!(!result["deferred"].as_array().unwrap().is_empty());
    assert_eq!(
        report(
            dir,
            &good,
            &["run", "--checked", "--json", "--select", "answer"]
        )["values"]["answer"],
        42
    );
    failure(invoke(dir, &good, &["run"]), "R003");
    put(dir, "missing.ttl", "<urn:ex:bo> a <urn:ex:Staff> .");
    let doc = report(dir, &good, &["run", "--checked", "--json"]);
    let checks = doc["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 5);
    assert!(checks.iter().all(|c| c["status"] == "established"));
    let proof = &checks.iter().find(|c| c["column"] == "result").unwrap()["evidence"];
    assert_eq!(proof["steps"][0]["origins"][0]["events"], json!([1]));
}

#[test]
fn a_streaming_shaped_request_distinguishes_a_primitive_hint_from_a_class() {
    let dir = tempdir().unwrap();
    let d = dir.path();
    put(d, "in.ttl", "<urn:ex:q> <urn:ex:has> <urn:ex:bo> .");
    let src = r#"
        :: = <urn:ex:>.
        ctx = snapshot(load("./in.ttl"), infer: none).
        p = pattern(?r: IRI) { q has ?r. }.
        rows = match(ctx,p).
        why(rows,r:bo).
    "#;
    let p = put(d, "program.rdfx", src);
    let doc = report(d, &p, &["run", "--checked", "--json"]);
    assert_eq!(doc["values"]["rows"]["keys"], json!([["urn:ex:bo"]]));
    put(d, "program.rdfx", &src.replace("r: IRI", "r: ::IRI"));
    failure(invoke(d, &p, &["run", "--checked", "--json"]), "E004");
}

#[test]
fn owl_derivation_and_structural_checks_reach_why() {
    let tmp = tempdir().unwrap();
    let run = |name: &str| report(tmp.path(), &example(name), &["run", "--checked", "--json"]);
    let doc = run("reasoning/inference.rdfx");
    assert_eq!(doc["values"]["before"]["keys"], json!([]));
    assert_eq!(
        doc["values"]["after"]["keys"],
        json!([[
            "https://example.org/review/bo",
            "https://example.org/review/lab"
        ]])
    );
    let step = &doc["observations"][0]["witnesses"][0][0];
    assert!(has_rule(&step["derivations"][0], "prp-inv1"));
    assert_eq!(step["checks"][0]["status"], "established");
    assert!(has_rule(&step["checks"][1]["evidence"], "rdfs3"));
    let doc = run("reasoning/contracts.rdfx");
    assert_eq!(doc["observations"][0]["status"], "established");
    let check = &doc["observations"][1]["witnesses"][0][0]["checks"][0];
    assert!(has_rule(&check["evidence"], "rdfs9"));
    assert!(has_rule(&check["evidence"], "rdfs3"));
    assert!(check["site"].as_str().unwrap().contains("contracts.rdfx:"));
    assert_eq!(
        run("reasoning/variance.rdfx")["observations"],
        json!([true, true])
    );
}

#[test]
fn inspection_keeps_unknown_and_refuted_keys_checked_run_releases_neither() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let p = put(
        d,
        "obligations.rdfx",
        r#"
        :: = <urn:ex:>.
        owl:: = <http://www.w3.org/2002/07/owl#>.
        g = graph {
            Staff owl::disjointWith Guest.
            q { has bo, cy, di }. bo: Guest. di: Staff.
        }.
        ctx = materialize(g,owlRL).
        people = pattern(?r: Staff) { q has ?r. }.
        result = checkTypes(ctx,people).
        why(result,r:bo).
        checkTypes(ctx,cy,Staff).
        checkTypes(ctx,bo,Staff | Guest).
    "#,
    );
    let out = invoke(d, &p, &["run", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("E004"), "{stderr}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = &doc["values"]["result"];
    assert_eq!(rows["keys"].as_array().unwrap().len(), 3);
    let unmet = rows["unproven"].as_array().unwrap();
    assert_eq!(unmet.len(), 2);
    assert!(
        unmet
            .iter()
            .any(|p| p["status"] == "unknown" && p["value"] == "urn:ex:cy")
    );
    assert!(
        unmet
            .iter()
            .any(|p| p["status"] == "refuted" && p["value"] == "urn:ex:bo")
    );
    let refused = &doc["observations"][0]["witnesses"][0][0]["checks"][0];
    assert_eq!(refused["evidence"]["roots"].as_array().unwrap().len(), 2);
    assert_eq!(doc["observations"][1]["status"], "unknown");
    assert_eq!(doc["observations"][2]["status"], "established");
    for p in [p, example("queries/hints.rdfx")] {
        failure(invoke(d, &p, &["run", "--checked", "--json"]), "E004");
    }
}

#[test]
fn terminal_explanations_separate_target_policy_from_data_and_identify_bad_values() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let targets = success(invoke(dir, &example("reasoning/targets.rdfx"), &["run"]));
    let (policy, data) = targets.split_once("data evidence").unwrap();
    assert!(policy.contains("selected by policy"));
    assert!(policy.contains("contact sh::targetClass Researcher."));
    assert!(data.contains("bo rdf::type Researcher. rdfs3"));
    assert!(data.contains("expected at least 1 distinct value, found 0"));
    assert!(!data.contains("affected value"));

    let f = put(
        dir,
        "values.rdfx",
        r#"
        :: = <urn:test:>.
        sh:: = <http://www.w3.org/ns/shacl#>.
        data = graph { bo { employer lab, west }. lab: Company. }.
        policy = graph {
            jobs { sh::targetNode bo; sh::property { sh::path employer; sh::class Company } }.
        }.
        validate(data, policy).
    "#,
    );
    let raw = success(invoke(dir, &f, &["run"]));
    assert!(raw.contains("bo employer west. asserted"), "{raw}");
    assert!(raw.contains("affected value · west"));
    assert!(!raw.contains("affected value · lab"));
}

#[test]
fn reports_and_alias_views_remain_queryable_and_explicit() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let run = |name: &str| report(d, &example(name), &["run", "--json"]);
    let doc = run("reasoning/aliases.rdfx");
    for (name, values) in [
        ("raw", [true, false]),
        ("inferred", [false, false]),
        ("canonical", [true, true]),
        ("edited", [true, false]),
    ] {
        assert_eq!(doc["values"][name], json!(values))
    }
    report(
        d,
        &example("reasoning/aliases.rdfx"),
        &["run", "--checked", "--json"],
    );
    let doc = run("reasoning/targets.rdfx");
    assert_eq!(doc["observations"][0]["targets"], json!([]));
    let issue = &doc["observations"][1]["results"][0];
    assert_eq!(issue["focus"], "https://example.org/review/bo");
    assert_eq!(issue["path"], "https://example.org/review/email");
    assert_eq!(issue["count"], 0);
    assert!(issue["value"].is_null());
    assert!(has_rule(&issue["evidence"], "rdfs3"));
    assert!(has_rule(&issue["source"], "asserted"));
    let doc = run("reasoning/qualified.rdfx");
    let issue = &doc["observations"][0]["results"][0];
    assert_eq!(
        issue["component"],
        "http://www.w3.org/ns/shacl#XoneConstraintComponent"
    );
    assert_eq!(issue["branches"].as_array().unwrap().len(), 2);
    assert!(
        issue["branches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["conforms"] == true)
    );
    let doc = run("reasoning/scoped.rdfx");
    assert_eq!(doc["values"]["errors"]["conforms"], false);
    assert_eq!(doc["values"]["after"]["targets"], json!([]));
    assert_eq!(doc["values"]["original"]["conforms"], false);
    let doc = run("reasoning/reports.rdfx");
    assert_eq!(
        doc["observations"][0]["keys"],
        json!([[
            "https://example.org/review/bo",
            "https://example.org/review/employer",
            "http://www.w3.org/ns/shacl#MaxCountConstraintComponent"
        ]])
    );
    for path in [
        "reasoning/targets.rdfx",
        "reasoning/qualified.rdfx",
        "reasoning/reports.rdfx",
        "reasoning/anonymous.rdfx",
        "reasoning/existence.rdfx",
    ] {
        failure(
            invoke(d, &example(path), &["run", "--checked", "--json"]),
            "V004",
        );
    }
}
