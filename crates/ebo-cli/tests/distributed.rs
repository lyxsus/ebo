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

#[test]
fn cli_worker_events_survive_pause_replay_and_loss_without_changing_results() {
    use ebo_runtime::program::execution::{
        Kind, Phase,
        stream::{Frame, Replay},
    };
    let dir = tempdir().unwrap();
    let grant = example("compiler/workers.json");
    let ordinary = read(launch(
        "run",
        "currentView",
        &grant,
        &dir.path().join("plain"),
        &["--verify"],
    ));
    let observed = |op: &str, name: &str, dest: &str, extra: &[&str]| {
        let path = dir.path().join(name);
        let mut args = extra.to_vec();
        args.extend(["--observe", path.to_str().unwrap()]);
        let out = read(launch(
            op,
            "currentView",
            &grant,
            &dir.path().join(dest),
            &args,
        ));
        let content = fs::read_to_string(path).unwrap();
        for marker in [
            "https://",
            "projection",
            "values",
            "mask",
            "review/east",
            "grants",
            "deployment",
        ] {
            assert!(!content.contains(marker));
        }
        let frames: Vec<_> = content
            .split_inclusive('\n')
            .map(|line| {
                assert!(line.len() <= 4096);
                Frame::parse(line.as_bytes()).unwrap()
            })
            .collect();
        let mut replay = Replay::new(frames[0].identity);
        for frame in frames.iter().rev() {
            assert!(replay.apply(frame.clone()).unwrap());
            assert!(!replay.apply(frame.clone()).unwrap());
        }
        assert!(!replay.has_gaps());
        for event in frames.iter().filter(|e| e.kind == Kind::ShardWorker) {
            let parent = frames.iter().find(|f| Some(f.key) == event.parent).unwrap();
            assert_eq!(parent.kind, Kind::ShardRequest);
            assert!(event.producer.worker_id.is_some());
            assert!(event.producer.worker_epoch > 0);
        }
        (out, frames)
    };
    let (same, normal) = observed("run", "normal.ndjson", "checked", &["--verify"]);
    assert_eq!(same, ordinary);
    for phase in [Phase::Started, Phase::Completed] {
        assert_eq!(
            normal
                .iter()
                .filter(|e| e.kind == Kind::ShardWorker && e.phase == phase)
                .count(),
            3
        );
    }
    let (paused, prefix) = observed("run", "paused.ndjson", "resume", &["--pause-after", "2"]);
    assert_eq!(paused["result"]["status"], "paused");
    assert!(
        prefix
            .iter()
            .any(|e| e.kind == Kind::Distributed && e.phase == Phase::Paused)
    );
    let (done, later) = observed("resume", "next.ndjson", "resume", &["--verify"]);
    assert_eq!(done["result"], ordinary["result"]);
    assert_ne!(prefix[0].identity.run, later[0].identity.run);
    assert_eq!(
        later.iter().filter(|e| e.phase == Phase::Replayed).count(),
        2
    );
    assert_eq!(
        later
            .iter()
            .filter(|e| e.kind == Kind::ShardWorker && e.phase == Phase::Completed)
            .count(),
        1
    );
    let (repeat, replayed) = observed("resume", "again.ndjson", "resume", &["--verify"]);
    assert_eq!(repeat["transport"]["commands"], 0);
    assert!(!replayed.iter().any(|e| e.kind == Kind::ShardWorker));
    let (out, events) = observed(
        "run",
        "loss.ndjson",
        "loss",
        &[
            "--drop",
            "https://example.org/review/east",
            "--reverse",
            "--verify",
        ],
    );
    assert_eq!(out["result"], ordinary["result"]);
    let lost = events.iter().find(|e| e.phase == Phase::Lost).unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.phase == Phase::Accepted && e.retry_of.contains(&lost.key))
    );

    let previous = dir.path().join("normal.ndjson");
    let original = fs::read(&previous).unwrap();
    failure(
        launch(
            "run",
            "currentView",
            &grant,
            &dir.path().join("collision"),
            &["--observe", previous.to_str().unwrap()],
        ),
        "observation file",
    );
    assert_eq!(fs::read(previous).unwrap(), original);
}
