use serde_json::{Value, json};
use std::process::Command;

const SOURCE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/logic/rules.rdfx"
);
fn invoke(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn source_rules_agree_with_native_review_and_reflect_their_proofs() {
    let declarations = invoke(&["typecheck", "--json", SOURCE]);
    assert_eq!(declarations["ok"], true);
    let run = invoke(&["run", "--checked", "--json", SOURCE]);
    let review = invoke(&[
        "run",
        "--json",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/review.rdfx"),
    ]);
    let v = &run["values"];
    assert_eq!(v["answers"]["keys"], review["keys"]);
    assert_eq!(v["checked"], true);
    assert_eq!(v["roots"]["witness_count"], 2);
    assert_eq!(v["heads"]["witness_count"], 2);
    assert_eq!(v["support"]["status"], "proved");
    assert_eq!(
        v["support"]["nodes"].as_array().unwrap().last().unwrap()["supports"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        v["inherit"]["head"],
        json!([
            "?x",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            "?b"
        ])
    );
    assert!(
        v["support"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["origins"][0]["events"] == json!([1]))
    );
    assert_eq!(v["run"]["rounds"], 2);
}
