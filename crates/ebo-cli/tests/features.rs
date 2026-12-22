mod common;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tempfile::tempdir;

fn source(dir: &Path, body: &str) -> PathBuf {
    put(
        dir,
        "main.ebo",
        &format!(
            "...std::tensor::prelude. ...std::rdf::prelude. ...std::prelude. :: = <urn:t:>. {body}"
        ),
    )
}
fn values(dir: &Path, body: &str) -> Value {
    report(dir, &source(dir, body), &["run", "--checked", "--json"])["values"].take()
}
fn fixture(name: &str) -> Value {
    let temp = tempdir().unwrap();
    report(
        temp.path(),
        &example(&format!("features/{name}.ebo")),
        &["run", "--checked", "--json"],
    )["values"]
        .take()
}

#[test]
fn keys_are_identities_not_offsets_or_profiles() {
    let v = fixture("strict");
    assert_eq!(v["row"], 5000.0);
    assert_eq!(v["X"], v["inferred"]);
    assert_eq!(v["X"]["shape"], json!([2, 2]));
    assert_eq!(v["A"]["preview"], json!([true, false]));
    assert_eq!(v["whySalary"]["paths"][0]["witness_count"], 1);
    assert_eq!(v["whySalary"]["snapshot"], v["X"]["axes"][0]["snapshot"]);
    let tmp = tempdir().unwrap();
    let v = values(
        tmp.path(),
        r#"
        bo { age 7; salary 2 }. cy { age 7; salary 2 }. ada { salary 9; age 8 }.
        keys = subjects(self,[::cy, ::bo]).
        more = subjects(self,[::cy, ::ada, ::bo]).
        X: Float32[keys, [salary, age]] = keys::{age,salary}.
        Y: Float32[more, [age, salary]] = more::{salary,age}.
        row = [X[::bo, age], Y[::bo, age]].
        ev = cellEvidence(Y, ::cy, age).
        partial: Float32[_, [salary, age]] = more::{salary, age}.
    "#,
    );
    assert_eq!(v["X"]["preview"], json!([2.0, 7.0, 2.0, 7.0]));
    assert_eq!(
        v["Y"]["axes"][0]["keys"],
        json!(["urn:t:ada", "urn:t:bo", "urn:t:cy"])
    );
    assert_eq!(
        v["partial"]["preview"],
        json!([9.0, 8.0, 2.0, 7.0, 2.0, 7.0])
    );
    assert_eq!(v["row"], json!([7.0, 7.0]));
    assert_eq!(v["ev"]["row"], "urn:t:cy");
}
#[test]
fn absence_is_the_only_state_that_can_be_filled() {
    let v = fixture("optional");
    assert_eq!(v["raw"]["cells"][1]["status"], "present");
    assert_eq!(v["raw"]["cells"][3]["status"], "absent");
    assert_eq!(v["mask"]["preview"], json!([true, true, true, false]));
    assert_eq!(v["filled"]["preview"], json!([30.0, 0.0, 40.0, 0.0]));
    assert_eq!(
        v["subset"]["axes"][0]["keys"],
        json!(["https://example.org/bo"])
    );
    let temp = tempdir().unwrap();
    let v = values(
        temp.path(),
        r#"
        P = shape { age: Int; salary: Int? }.
        bo { age 1; salary 0 }.
        cy age 2.
        di { age 3; salary 2, 3 }.
        eli { age 4; salary "75" }.
        finn { age 5; salary "bad"^^<http://www.w3.org/2001/XMLSchema#integer> }.
        g = snapshot(self, complete: [age]).
        people = subjects(self, [::cy, ::di, ::bo, ::eli, ::finn]).
        X: Float32?[_, _] = people::{salary}.
        filled = fill(X, 7).
        mask = present(X).
        after = present(filled).
        origin = cellEvidence(filled, ::cy, salary).
        selected = completeRows(X).
        local = X[::bo, salary].
        partial = subjects(g, [::cy]).
        unknownSalary: Float32?[_,_] = partial::{salary}.
        denied = view(P, partial, denied: [salary]).
        blocked: Float32?[_,_] = denied::{salary}.
        offline = view(P, partial, unavailable: [salary]).
        pending: Float32?[_,_] = offline::{salary}.
        u = fill(unknownSalary, 3).
        b = present(blocked).
        q = fill(pending, 3).
    "#,
    );
    assert_eq!(v["local"], 0.0);
    assert_eq!(v["filled"]["cells"][0]["value"], 0.0);
    assert_eq!(v["filled"]["cells"][1]["value"], 7.0);
    assert_eq!(v["after"], v["mask"]);
    assert_eq!(v["origin"]["imputed"], true);
    assert_eq!(v["selected"]["preview"], json!([0.0]));
    for key in ["X", "filled", "mask"] {
        for i in 2..5 {
            assert_eq!(v[key]["cells"][i]["status"], "invalid", "{key}[{i}]");
            assert!(v[key]["cells"][i]["value"].is_null())
        }
    }
    for (key, status) in [("u", "unknown"), ("b", "denied"), ("q", "unavailable")] {
        assert_eq!(v[key]["cells"][0]["status"], status)
    }
}
#[test]
fn strict_conversion_reports_row_field_revision_and_numeric_errors() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    for (facts, expect) in [
        ("bo: Person.", "absence"),
        ("bo { salary 7, 8 }.", "2"),
        (r#"bo salary "12"."#, "invalid"),
        (
            r#"bo salary "1e60"^^<http://www.w3.org/2001/XMLSchema#double>."#,
            "outside Float32",
        ),
        (
            r#"bo salary "NaN"^^<http://www.w3.org/2001/XMLSchema#double>."#,
            "outside Float32",
        ),
        (
            r#"bo salary "1e"^^<http://www.w3.org/2001/XMLSchema#decimal>."#,
            "invalid",
        ),
    ] {
        let path = source(
            d,
            &format!("{facts} data = subjects(self,[::bo]). X: Float32[_,_] = data::{{salary}}."),
        );
        let err = failure(invoke(d, &path, &["run", "--checked"]), "F001");
        for hint in [expect, "urn:t:bo", "urn:t:salary", "DEFAULT"] {
            assert!(err.contains(hint), "{err}")
        }
    }
    for (expr, why) in [
        (
            "X: Float32[keys, [age,salary]] = keys::{age}.",
            "missing field",
        ),
        (
            "X: Float32[keys, [age]] = keys::{age,salary}.",
            "extra field",
        ),
        ("X: Float32[[::cy], [age]] = keys::{age}.", "missing row"),
        (
            "X: Float32[other, [age]] = keys::{age}.",
            "snapshot mismatch",
        ),
        ("A: Bool[keys, other] = edge(age).", "same graph snapshot"),
        ("A: Bool[[::bo], [::cy]] = edge(age).", "graph-bound"),
        ("X: Float32?[keys] = keys::{age}.", "two keyed axes"),
        ("X: Float32[keys,keys] = edge(age).", "Bool"),
        ("X = Float32?[1,2].", "annotation"),
        (
            "X = categorical(::cy,[::bo],unknown:\"error\").",
            "unknown category",
        ),
    ] {
        let path = source(
            d,
            &format!(
                "bo {{ age 1; salary 2 }}. keys = subjects(self,[::bo]). other=subjects(snapshot(self,complete:true),[::bo]). {expr}"
            ),
        );
        failure(invoke(d, &path, &["run", "--checked"]), why);
    }
}
#[test]
fn partial_incidence_keeps_unknown_edges_unresolved() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let code = "p author bo. v = snapshot(self). papers = subjects(v,[::p]). people = subjects(v,[::bo,::cy]).";
    let v = values(
        d,
        &format!("{code} A: Bool?[papers,people] = edge(author). mask=present(A)."),
    );
    assert_eq!(v["A"]["cells"][0]["value"], true);
    assert_eq!(v["A"]["cells"][1]["status"], "unknown");
    assert_eq!(v["mask"]["cells"][1]["status"], "unknown");
    let path = source(d, &format!("{code} A: Bool[papers,people] = edge(author)."));
    failure(invoke(d, &path, &["run"]), "exclusion evidence");
    let v = values(
        d,
        &format!(
            "{} A: Bool[papers,people] = pattern(?p,?who) {{ ?p author ?who. }}.",
            code.replace("snapshot(self)", "snapshot(self,complete:[author])")
        ),
    );
    assert_eq!(v["A"]["preview"], json!([true, false]));
}
#[test]
fn computed_features_keep_driving_keys_repeated_values_and_shared_gradients() {
    let v = fixture("computed");
    let preview = v["X"]["preview"].as_array().unwrap();
    assert_eq!(v["counts"]["values"], json!([2, 1]));
    assert_eq!(preview[2], 2.0);
    assert_eq!(preview[5], 1.0);
    assert_eq!(v["citationTotal"], 20.0);
    let v = fixture("gradients");
    assert_eq!(v["categories"]["values"], json!([1, 1, 0]));
    assert_eq!(v["gradientByCategory"]["preview"], json!([1.0, 2.0, 0.0]));
    let tmp = tempdir().unwrap();
    let v = values(
        tmp.path(),
        r#"
        bo { employer lab, university }. lab salary 5000. university salary 5000.
        pay(company) = unique(company::salary).
        payments = map(pay,self[::bo]::employer).
        total = sum(payments).
        one = count(self[::bo]::employer::salary).
        unknown = categorical(::new, [::a, ::other], unknown: ::other).
    "#,
    );
    assert_eq!(v["payments"]["values"], json!([5000, 5000]));
    assert_eq!(v["total"], 10000);
    assert_eq!(v["one"], 1);
    assert_eq!(v["unknown"], 1);
}
#[test]
fn refresh_reuses_only_proven_local_results_and_recomputes_both_probabilities() {
    let v = fixture("edits");
    assert_eq!(v["updated"], v["fresh"]);
    assert_eq!(v["distribution"], v["reference"]);
    assert_eq!(v["recomputed"].as_array().unwrap().len(), 1);
    assert_eq!(v["recomputed"][0]["items"][0], "https://example.org/bo");
    for i in 0..2 {
        assert_ne!(
            v["originalDistribution"]["preview"][i],
            v["distribution"]["preview"][i]
        )
    }
}
