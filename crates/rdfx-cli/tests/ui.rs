mod common;
use common::*;
use serde_json::{Value, json};
use std::{
    fs,
    process::{Command, Output},
};
use tempfile::tempdir;

const Q: &str = "https://example.org/review/q";
const ELI: &str = "https://example.org/review/eli";
fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .current_dir(example("ui"))
        .args(args)
        .output()
        .unwrap()
}
fn read(args: &[&str]) -> Value {
    serde_json::from_str(&success(cli(args))).unwrap()
}
#[test]
fn replanning_is_optional_and_cannot_change_policy() {
    let dir = tempdir().unwrap();
    let file = example("ui/assignment.rdfx");
    let ordinary = report(dir.path(), &file, &["run", "--checked", "--json"]);
    let eli = json!([Q, ELI]);
    let plain = &ordinary["values"]["viewNow"]["items"];
    assert_eq!(plain[1]["key"], eli);
    assert_eq!(plain.as_array().unwrap().len(), 2);
    assert_eq!(
        ordinary["observations"][1]["reason"]["kind"],
        "insufficient_count"
    );
    assert_eq!(ordinary["observations"][2]["reason"]["kind"], "excluded");
    assert_eq!(ordinary["observations"][3]["reason"]["count"], 1);
    let ranked = read(&[
        "ui",
        "replay",
        "assignment.rdfx",
        "history",
        "--model",
        "ranker.json",
        Q,
        ELI,
    ]);
    let a = &ranked["frames"][0]["display"];
    let b = &ranked["frames"][1]["display"];
    assert_eq!(a["render"]["items"][0]["key"], eli);
    assert_eq!(a["render"]["items"][0]["score"], 0.);
    assert_eq!(a["state"], b["state"]);
    assert_eq!(b["render"]["items"][0]["key"], eli);
    assert!(b["render"]["items"][0]["score"].is_null());
    assert!(b["render"]["ranking"].as_str().unwrap().contains("stale"));
    let bad = put(dir.path(), "invalid.rdfx", "cards(2, 3, 4).");
    let rejected = invoke(dir.path(), &bad, &["typecheck", "--json"]);
    assert!(!rejected.status.success());
    let report: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 3);
    assert_eq!(report["diagnostics"][0]["code"], "T001");
}
#[test]
fn trace_keeps_old_responses_separate_from_new_intents() {
    let trace = read(&[
        "ui",
        "trace",
        "../review.ttl",
        "assignment.rdfx",
        "allowed",
        "trace.json",
        "--permit",
        "one",
        "--permit",
        "two",
        "--permit",
        "stale",
    ]);
    let steps = &trace["steps"];
    assert_eq!(steps[12]["event"]["result"]["status"], "refused");
    assert_eq!(steps[16]["event"]["result"], steps[19]["event"]["result"]);
    assert_eq!(steps[18]["event"]["status"], "cancellationRequested");
    assert_eq!(
        steps[22]["display"]["state"]["pending"],
        json!({"two":[Q,ELI]})
    );
    assert_eq!(trace["sequence"], 3);
    let dir = tempdir().unwrap();
    let mut script: Value =
        serde_json::from_str(&fs::read_to_string(example("ui/trace.json")).unwrap()).unwrap();
    script["steps"][2]["grant"] = json!(true);
    let f = put(dir.path(), "forged.json", &script.to_string());
    failure(
        cli(&[
            "ui",
            "trace",
            "../review.ttl",
            "assignment.rdfx",
            "allowed",
            f.to_str().unwrap(),
        ]),
        "unknown field",
    );
}
#[test]
fn quoted_hypothesis_and_card_data_are_inert() {
    let v = read(&["ui", "inspect", "hypotheses.rdfx"]);
    assert_eq!(v["assertionsAdded"], 0);
    assert_eq!(v["hypotheses"][0]["assertedIn"], json!([]));
    let dir = tempdir().unwrap();
    let altered = fs::read_to_string(example("ui/cards.rdfx"))
        .unwrap()
        .replace("intent select; key [q, bo]", "intent select; key [q, eli]");
    let bad = put(dir.path(), "altered.rdfx", &altered);
    failure(
        cli(&[
            "ui",
            "inspect",
            bad.to_str().unwrap(),
            "https://example.org/review/first",
        ]),
        "disagree",
    );
}
#[test]
fn html_keeps_user_strings_inside_the_inert_payload() {
    let dir = tempdir().unwrap();
    let text = fs::read_to_string(example("ui/trace.json"))
        .unwrap()
        .replace("stop", "</script><script>unexpected()</script>");
    let input = put(dir.path(), "trace.json", &text);
    let html = success(cli(&[
        "ui",
        "--html",
        "trace",
        "../review.ttl",
        "assignment.rdfx",
        "allowed",
        input.to_str().unwrap(),
    ]));
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(html.contains(r"\u003c/script\u003e"));
    assert!(!html.contains("{{RDFX_TRACE}}"));
}
