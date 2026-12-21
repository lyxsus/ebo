mod common;
use common::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn law_based_set_observations_and_saturating_counts() {
    let file = example("compiler/represent.rdfx");
    let v = &report(
        file.parent().unwrap(),
        &file,
        &["run", "--json", "--checked"],
    )["values"];
    assert_eq!(v["onlySize"]["states"], 5);
    assert_eq!(v["liveSize"]["states"], 16);
    assert_eq!(v["changed"]["edits"].as_array().unwrap().len(), 1);
    assert_eq!(
        v["checks"],
        json!([
            2,
            2,
            true,
            [
                "https://example.org/review/west",
                "https://example.org/review/north"
            ],
            true
        ])
    );
    assert_eq!(v["known"]["answer"]["lowerBound"], 1);
    assert!(v["known"]["answer"]["contains"]["https://example.org/review/lab"].is_null());
    assert_eq!(v["block"]["bytes"], 1);
    assert_eq!(
        v["block"]["observations"],
        json!([true, true, false, true, false, true, true, false])
    );
}

#[test]
fn query_state_distinguishes_deletions_and_repairs_prediction() {
    let file = example("compiler/retain.rdfx");
    let v = &report(
        file.parent().unwrap(),
        &file,
        &["run", "--json", "--checked"],
    )["values"];
    assert_eq!(v["today"]["states"], 6);
    assert_eq!(v["future"]["states"], 256);
    assert_eq!(
        v["collision"]["answers"],
        json!(["accepted", "count ?w 1/2"])
    );
    assert_eq!(
        v["answers"],
        json!(["accepted", "accepted", "count ?w 1/2"])
    );
    assert_eq!(v["checked"], json!([true, true]));
    assert_eq!(v["patched"]["corrected"], true);
    assert_eq!(v["verified"], true);
}

#[test]
fn undeclared_observation_or_edit_is_rejected_in_source() {
    let tmp = tempdir().unwrap();
    let common = r#":: = <urn:k:>. layout=represent([a,b],observe:["contains"],contains:[a],complete:false,edits:"insert"). x=buildIndex(layout,[])."#;
    for (source, message) in [
        ("contains(x,a)", "unknown"),
        ("contains(x,b)", "undeclared"),
        ("size(x)", "complete"),
        (r#"updateIndex(x,[["remove",a]])"#, "edit outside"),
        (r#"updateIndex(x,[],base:"stale")"#, "stale"),
        ("buildIndex(layout,[c])", "outside"),
        (
            r#"represent([a],observe:["sequence"],edits:"insert",complete:true)"#,
            "observations",
        ),
        (
            r#"represent([a],observe:["size"],edits:"snapshot",complete:true,maxBits:0)"#,
            "bit bound",
        ),
    ] {
        let file = put(
            tmp.path(),
            "bad.rdfx",
            &format!("{common} result={source}."),
        );
        failure(invoke(tmp.path(), &file, &["run", "--json"]), message);
    }
}
