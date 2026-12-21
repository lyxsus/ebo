mod common;
use common::*;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const ROUTE: &str = "https://example.org/review/backward7";
const Q: &str = "https://example.org/review/q";
const BO: &str = "https://example.org/review/bo";

fn run<'a>(model: &'a str, kind: &'a str) -> [&'a str; 9] {
    [
        "run",
        "--json",
        "--checked",
        "--device",
        kind,
        "--model",
        model,
        "--allow-backward",
        ROUTE,
    ]
}

fn model(dir: &Path) -> String {
    let text = fs::read_to_string(example("neural/scorer.json")).unwrap();
    put(dir, "model.json", &text);
    text
}

#[test]
fn graph_and_frame_train_without_modifying_the_model() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let before = model(dir);
    let args = run("model.json", "cpu");
    let graph = report(dir, &example("neural/device.rdfx"), &args);
    let v = &graph["values"];
    assert_eq!(v["scores"], json!([[5.], [3.], [3.], [3.]]));
    assert_eq!(v["dw"], json!([[10., 11., 10.]]));
    assert_eq!(v["losses"], json!([10.5, 3.1171875]));
    assert_eq!(
        v["updated"],
        json!([[3.6875], [2.0625], [2.0625], [2.0625]])
    );
    let step = &v["step"];
    assert_eq!(step["weights"], json!([0.71875, 1.625]));
    assert_eq!(step["bias"], -0.28125);
    assert_eq!(step["parameterGradients"], json!([9., 12., 9.]));
    assert!(
        step["revision"]
            .as_str()
            .unwrap()
            .starts_with("urn:rdfx:update:")
    );
    let receipts = graph["device"].as_array().unwrap();
    for r in receipts {
        assert_eq!(r["actual"], "cpu");
        assert_eq!(r["reference"], "cpu-full");
        assert_eq!(r["maxAbsError"], 0.);
        assert_eq!(r["exactCounts"], true);
        assert!(r["sparseWords"].as_u64().unwrap() > 0);
        for key in ["input", "response", "model", "graphRevision", "featurePlan"] {
            assert_eq!(r[key].as_str().unwrap().len(), 64);
        }
    }
    assert_eq!(
        receipts.last().unwrap()["passes"],
        json!(["counts", "forward", "reverse", "parameters", "rescore"])
    );
    fs::copy(example("neural/frame.rdfx"), dir.join("frame.rdfx")).unwrap();
    let path = put(
        dir,
        "frame-step.rdfx",
        r#"
        f = frame(load("./frame.rdfx")).
        y = scoreFrame(f).
        step = trainFrame(f, keyed(keys(y), [2,1,1,1]), 1/32).
        dw = values(parameterGradients(step)).
        dx = values(featureGradients(step)).
    "#,
    );
    let other = report(dir, &path, &args);
    assert_eq!(other["values"]["step"], *step);
    assert_eq!(other["values"]["dw"], json!([[9., 12., 9.]]));
    assert_eq!(
        other["values"]["dx"],
        json!([[3., 6.], [2., 4.], [2., 4.], [2., 4.]])
    );
    let frame = &other["device"][0];
    assert_eq!(frame["input"], receipts[0]["input"]);
    assert_ne!(frame["response"], receipts[0]["response"]);
    assert!(frame["graphRevision"].is_null());
    assert_eq!(frame["passes"], json!(["forward"]));
    assert_eq!(fs::read_to_string(dir.join("model.json")).unwrap(), before);
}

#[test]
fn permissions_precision_and_stale_axes_are_checked() {
    let d = tempdir().unwrap();
    let dir = d.path();
    let text = model(dir);
    let path = example("neural/device.rdfx");
    let args = run("model.json", "cpu");
    failure(invoke(dir, &path, &args[..7]), "N004");
    let mut wrong = args;
    wrong[8] = "urn:other";
    failure(invoke(dir, &path, &wrong), "N004");
    failure(
        invoke(dir, &path, &["run", "--device", "metal"]),
        "--device requires",
    );
    failure(
        invoke(dir, &path, &run("model.json", "other")),
        "expected cpu",
    );
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace("../review.ttl", "./review.ttl");
    fs::copy(example("review.ttl"), dir.join("review.ttl")).unwrap();
    for (from, to, error) in [
        ("s7", "s8", "stale snapshot"),
        ("1 / 32", "0", "learning rate"),
        (
            "keys(prediction), [2",
            "keys(updatedScores(trainGraph(ctx, features, s7, upstream, 1/32))), [2",
            "ordered keys",
        ),
        (
            "?w { author ?r; topic ?t }.",
            "?w { author ?r }. ?v { topic ?t }.",
            "shared hidden key",
        ),
    ] {
        let file = put(dir, "bad.rdfx", &source.replace(from, to));
        failure(invoke(dir, &file, &args), error);
    }
    put(dir, "double.json", &text.replace("Float32", "Float64"));
    failure(invoke(dir, &path, &run("double.json", "metal")), "N003");
    let auto = report(dir, &path, &run("double.json", "auto"));
    assert_eq!(auto["values"]["losses"], json!([10.5, 3.1171875]));
    for r in auto["device"].as_array().unwrap() {
        assert_eq!(r["requested"], "auto");
        assert_eq!(r["actual"], "cpu");
        assert!(r["fallback"].as_str().unwrap().contains("Float32"));
    }
}

#[test]
fn same_counts_are_insufficient_to_retarget_a_cotangent() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    model(dir);
    let args = run("model.json", "cpu");
    // All three contractions give identical 4x2 matrices.
    let source = r#"
        :: = <https://example.org/review/>.
        a = snapshot(graph { w {author bo; writer bo; topic graphs}. }).
        b = snapshot(graph { w {author bo; writer bo; topic graphs}. bo: Reviewer. }).
        p = pattern(?r,?t) { ?w { author ?r; topic ?t }. }.
        q = pattern(?r,?t) { ?w { writer ?r; topic ?t }. }.
        y = scoreGraph(a,p,s7).
        u = keyed(keys(y), [1,2,3,4]).
        z = graphPullback(a,p,s7,u).
    "#;
    let file = put(dir, "same.rdfx", source);
    let out = report(dir, &file, &args);
    assert_eq!(out["values"]["y"]["rows"], json!([[1.], [0.], [0.], [0.]]));
    for other in ["b,p", "a,q"] {
        let file = put(
            dir,
            "cross.rdfx",
            &source.replace("graphPullback(a,p", &format!("graphPullback({other}")),
        );
        failure(invoke(dir, &file, &args), "ordered keys");
    }
}

#[test]
fn incremental_replay_runs_only_changed_rows_and_preserves_selection_while_present() {
    let d = tempdir().unwrap();
    let actual = report(
        &example("ui"),
        Path::new(BO),
        &[
            "ui",
            "replay",
            "live.rdfx",
            "history",
            "--live-ranker",
            "ranker.json",
            "--device",
            "cpu",
            Q,
        ],
    );
    let batches = actual["device"].as_array().unwrap();
    assert!(batches.iter().all(|r| r["exactScores"] == true));
    assert_eq!(
        batches
            .iter()
            .map(|r| r["dimensions"][0].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [2, 1, 1, 1]
    );
    let frames = actual["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 6);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame["verified"], true);
        let batch = [Some(0), Some(1), None, Some(2), None, Some(3)][index];
        assert_eq!(frame["deviceBatch"].as_u64(), batch);
        if let Some(i) = batch {
            assert_eq!(
                batches[i as usize]["snapshot"],
                frame["display"]["render"]["base"]
            );
            assert_eq!(
                batches[i as usize]["dimensions"][0],
                frame["rankWork"]["evaluated"]
            );
        }
        let selected = if index < 2 {
            json!([Q, BO])
        } else {
            Value::Null
        };
        let state = &frame["display"]["state"];
        assert_eq!(state["selected"], selected);
        assert_eq!(state["focus"], selected);
    }
    let model = example("neural/scorer.json");
    let data = report(
        d.path(),
        &example("neural/messages.rdfx"),
        &run(model.to_str().unwrap(), "cpu"),
    );
    assert_eq!(
        data["device"].as_array().unwrap().last().unwrap()["exactScores"],
        true
    );
}

#[test]
fn typecheck_distinguishes_call_sites_from_runtime_grants() {
    let tmp = tempdir().unwrap();
    let file = example("neural/device.rdfx");
    let checks = report(tmp.path(), &file, &["typecheck", "--json"]);
    let calls = checks["hostCalls"].as_array().unwrap();
    assert_eq!(calls.len(), 3);
    for (call, (operation, backward)) in calls.iter().zip([
        ("scoreGraph", false),
        ("graphPullback", true),
        ("trainGraph", true),
    ]) {
        assert_eq!(call["operation"], operation);
        assert_eq!(call["backward"], backward);
        assert!(call["site"].as_str().unwrap().contains("device.rdfx"));
    }
    // The editor must not guess authority based on spelling when the
    // name resolves to a user binding.
    let local = put(
        tmp.path(),
        "local.rdfx",
        "trainFrame(x) = x. result=trainFrame(4).",
    );
    assert!(report(tmp.path(), &local, &["typecheck", "--json"])["hostCalls"].is_null());
}

#[test]
fn continued_training_requires_fresh_labels_even_with_unchanged_keys() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    model(dir);
    let args = run("model.json", "cpu");
    let fit = report(dir, &example("neural/fit.rdfx"), &args);
    let values = &fit["values"];
    assert_eq!(values["original"], json!([[5.], [3.], [3.], [3.]]));
    assert_eq!(
        values["losses"],
        json!([10.5, 3.1171875, 0.9313030242919922, 0.2839613165706396])
    );
    for (left, right) in [("first", "second"), ("second", "third")] {
        assert_ne!(values[left]["revision"], values[right]["revision"]);
        assert_eq!(values[left]["lossAfter"], values[right]["lossBefore"]);
    }
    let receipts = fit["device"].as_array().unwrap();
    for pair in receipts.windows(2) {
        assert_eq!(pair[0]["graphRevision"], pair[1]["graphRevision"]);
        assert_eq!(pair[0]["featurePlan"], pair[1]["featurePlan"]);
    }
    fs::copy(example("neural/frame.rdfx"), dir.join("frame.rdfx")).unwrap();
    let text = r#"
        f = frame(load("./frame.rdfx")).
        initial = scoreFrame(f).
        labels = keyed(keys(initial),[2,1,1,1]).
        first = trainFrame(f,labels,1/32).
        second = continueTraining(first,labels,1/32).
    "#;
    let stale = put(dir, "stale.rdfx", text);
    failure(invoke(dir, &stale, &args), "ordered keys");
    let fresh = put(
        dir,
        "fresh.rdfx",
        &text.replace(
            "continueTraining(first,labels",
            "continueTraining(first,keyed(keys(updatedScores(first)),[2,1,1,1])",
        ),
    );
    let again = report(dir, &fresh, &args);
    assert_eq!(again["values"]["second"], values["second"]);
}
