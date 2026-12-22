mod common;
use common::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn launch(operation: &str, view: &str, grant: &Path, dir: &Path, opts: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "cluster", operation])
        .arg(example("compiler/distributed.ebo"))
        .args(["deployment", view])
        .arg(grant)
        .arg(dir)
        .args(opts)
        .output()
        .unwrap()
}
fn read(out: Output) -> Value {
    serde_json::from_str(&success(out)).unwrap()
}

#[test]
fn executable_workers_recover_partial_replies_and_detect_scope_changes() {
    let file = example("compiler/distributed.ebo");
    let preview = report(
        file.parent().unwrap(),
        &file,
        &["run", "--json", "--checked"],
    );
    assert_eq!(preview["values"]["clean"]["result"]["answer"], "accepted");
    assert_eq!(
        preview["values"]["withoutWest"]["result"]["answer"],
        "accepted"
    );
    assert_eq!(
        preview["values"]["dropped"]["result"]["answer"],
        "count ?w 1/2"
    );
    let dir = tempdir().unwrap();
    let grant = example("compiler/workers.json");
    let paused = read(launch(
        "run",
        "currentView",
        &grant,
        dir.path(),
        &["--pause-after", "2"],
    ));
    assert_eq!(paused["result"]["status"], "paused");
    assert_eq!(paused["transport"]["commands"], 3);
    failure(
        launch("resume", "otherView", &grant, dir.path(), &[]),
        "different contract",
    );
    let done = read(launch(
        "resume",
        "currentView",
        &grant,
        dir.path(),
        &["--verify"],
    ));
    assert_eq!(done["transport"]["commands"], 1);
    assert_eq!(done["referenceVerified"], true);
    assert_eq!(done["resumedEvents"], 2);
    let replay = read(launch(
        "resume",
        "currentView",
        &grant,
        dir.path(),
        &["--verify"],
    ));
    assert_eq!(replay["checkpoint"], done["checkpoint"]);
    assert_eq!(replay["transport"]["commands"], 0);
    assert_eq!(replay["result"], done["result"]);
    let rev = read(launch(
        "run",
        "currentView",
        &grant,
        &dir.path().join("reverse"),
        &["--reverse", "--verify"],
    ));
    assert_eq!(rev["result"], done["result"]);
    let retry = read(launch(
        "run",
        "currentView",
        &grant,
        &dir.path().join("retry"),
        &["--drop", "https://example.org/review/east", "--verify"],
    ));
    assert_eq!(retry["transport"]["failures"].as_array().unwrap().len(), 1);
    assert_eq!(retry["result"], done["result"]);
    let outside = read(launch(
        "run",
        "changedScope",
        &grant,
        &dir.path().join("drift"),
        &["--verify"],
    ));
    assert_eq!(outside["transport"]["commands"], 0);
    assert_eq!(outside["result"]["status"], "fallback");
    let path = dir.path().join("prefix-02.json");
    let mut entry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    entry["checkpoint"]["events"][0]["reply"]["values"] = json!(255);
    fs::write(path, entry.to_string()).unwrap();
    failure(
        launch("resume", "currentView", &grant, dir.path(), &[]),
        "corrupt",
    );
}

#[test]
fn local_grant_is_required_for_projection_and_independent_check() {
    let dir = tempdir().unwrap();
    let denied = put(dir.path(), "denied.json", r#"{"grants":{}}"#);
    failure(
        launch("run", "currentView", &denied, dir.path(), &[]),
        "denied",
    );
    assert!(!dir.path().join("prefix-00.json").exists());
    let mut grant: Value =
        serde_json::from_str(&fs::read_to_string(example("compiler/workers.json")).unwrap())
            .unwrap();
    grant["allowReference"] = json!(false);
    let restricted = put(dir.path(), "limited.json", &grant.to_string());
    failure(
        launch("run", "currentView", &restricted, dir.path(), &["--verify"]),
        "full-view grant",
    );
    let r = read(launch("run", "changedScope", &restricted, dir.path(), &[]));
    assert_eq!(r["result"]["status"], "residual");
    assert!(r["result"]["answer"].is_null());
    assert!(r["transport"]["launched"].as_array().unwrap().is_empty());
}
