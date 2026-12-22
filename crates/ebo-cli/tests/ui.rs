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
    Command::new(env!("CARGO_BIN_EXE_ebo"))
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
    let file = example("ui/assignment.ebo");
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
        "app",
        "ui",
        "replay",
        "assignment.ebo",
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
    let bad = put(dir.path(), "invalid.ebo", "cards(2, 3, 4).");
    let rejected = invoke(dir.path(), &bad, &["check", "--json"]);
    assert!(!rejected.status.success());
    let report: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 3);
    assert_eq!(report["diagnostics"][0]["code"], "T001");
}
#[test]
fn trace_keeps_old_responses_separate_from_new_intents() {
    let trace = read(&[
        "app",
        "ui",
        "trace",
        "../review.ttl",
        "assignment.ebo",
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
            "app",
            "ui",
            "trace",
            "../review.ttl",
            "assignment.ebo",
            "allowed",
            f.to_str().unwrap(),
        ]),
        "unknown field",
    );
}
#[test]
fn quoted_hypothesis_and_card_data_are_inert() {
    let v = read(&["app", "ui", "inspect", "hypotheses.ebo"]);
    assert_eq!(v["assertionsAdded"], 0);
    assert_eq!(v["hypotheses"][0]["assertedIn"], json!([]));
    let dir = tempdir().unwrap();
    let altered = fs::read_to_string(example("ui/cards.ebo"))
        .unwrap()
        .replace("intent select; key [q, bo]", "intent select; key [q, eli]");
    let bad = put(dir.path(), "altered.ebo", &altered);
    failure(
        cli(&[
            "app",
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
        "app",
        "ui",
        "trace",
        "--html",
        "../review.ttl",
        "assignment.ebo",
        "allowed",
        input.to_str().unwrap(),
    ]));
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(html.contains(r"\u003c/script\u003e"));
    assert!(!html.contains("{{EBO_TRACE}}"));
}

#[test]
fn watched_shortlist_updates_proofs_features_and_selection_independently() {
    let bo = "https://example.org/review/bo";
    let text = success(cli(&[
        "run",
        "--checked",
        "--select",
        "history",
        "--live-ranker",
        "ranker.json",
        "live.ebo",
    ]));
    assert!(text.contains("1. q / eli · score 0"));
    assert!(text.contains("scored 1 · reused 1"));
    assert!(text.contains("history[2] · 1 eligible"));
    let key = json!([Q, bo]);
    let report = read(&[
        "run",
        "--checked",
        "--json",
        "--live-ranker",
        "ranker.json",
        "live.ebo",
    ]);
    let v = &report["values"];
    assert_eq!(v["w1"]["maintenance"]["evaluated"], 1);
    assert_eq!(v["w1"]["maintenance"]["reused"], 4);
    assert_eq!(v["w1"]["maintenance"]["partition"], json!(["?r"]));
    assert_eq!(v["w1"]["evidenceChanged"], json!([[bo]]));
    assert_eq!(v["w2"]["removed"], json!([[bo]]));
    assert_eq!(v["changes"]["rescored"], json!([key]));
    assert_eq!(v["stale"]["accepted"], false);
    assert_eq!(v["stale"]["eligible"], false);
    let explanations = &report["observations"];
    assert_eq!(explanations[0]["present"], true);
    assert_eq!(explanations[1]["reason"]["count"], 1);
    assert_eq!(explanations[2]["reason"]["pattern"], "colleague");
    assert_eq!(explanations[3]["reason"]["kind"], "insufficient_count");
    assert_eq!(explanations[4]["reason"]["kind"], "excluded");
    let replay = read(&[
        "app",
        "ui",
        "replay",
        "live.ebo",
        "history",
        "--live-ranker",
        "ranker.json",
        Q,
        bo,
    ]);
    let frames = replay["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 6);
    for (i, f) in frames.iter().enumerate() {
        assert_eq!(f["verified"], true);
        assert_eq!(f["maintenance"]["strategy"], "partitioned");
        assert_eq!(f["features"]["strategy"], "positive");
        assert_eq!(f["features"]["reusedDelta"], i > 0);
        assert_eq!(f["rankWork"]["evaluated"], [2, 1, 0, 1, 0, 1][i]);
        assert_eq!(f["rankWork"]["reused"], usize::from(i > 0));
        let axes = &f["rankerInput"]["axes"][0];
        assert_eq!(f["rankerInput"]["snapshot"], f["display"]["render"]["base"]);
        if matches!(i, 2 | 4) {
            assert_eq!(axes, &json!([ELI]));
            assert_eq!(f["rankerInput"]["values"], json!([[1., 1.]]));
        } else {
            assert_eq!(axes, &json!([bo, ELI]));
        }
        for k in ["selected", "focus"] {
            assert_eq!(
                f["display"]["state"][k],
                if i < 2 { key.clone() } else { Value::Null }
            );
        }
    }
    assert_eq!(frames[0]["rankerInput"]["values"][0], json!([1., 2.]));
    assert_eq!(frames[1]["rankerInput"]["values"][0], json!([1., 1.]));
    assert_eq!(frames[0]["display"]["render"]["items"][1]["score"], -1.);
    assert_eq!(frames[1]["display"]["render"]["items"][0]["score"], 0.);
    assert_eq!(frames[1]["changes"]["evidenceChanged"], json!([key]));
    assert_eq!(
        frames[0]["display"]["handles"],
        frames[1]["display"]["handles"]
    );
    assert_ne!(
        frames[0]["display"]["handles"][0]["handle"],
        frames[3]["display"]["handles"][0]["handle"]
    );
    let fixed = read(&[
        "app",
        "ui",
        "replay",
        "live.ebo",
        "history",
        "--model",
        "ranker.json",
    ]);
    assert!(
        fixed["frames"][1]["display"]["render"]["ranking"]
            .as_str()
            .unwrap()
            .contains("stale")
    );
    assert!(fixed["frames"][1]["rankerInput"].is_null());
    let html = success(cli(&[
        "app",
        "ui",
        "replay",
        "--html",
        "live.ebo",
        "history",
        "--live-ranker",
        "ranker.json",
        Q,
        bo,
    ]));
    assert!(
        html.contains("Outside the shortlist")
            && html.contains("insufficient_count")
            && html.contains("rankerInput")
    );
}

#[test]
fn mismatched_feature_snapshots_and_untracked_views_fail_before_scoring() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let program = put(
        dir,
        "views.ebo",
        r#"
        :: = <urn:example:>.
        g = graph { q optedIn bo. a { author bo; topic logic }. }.
        users = pattern(?r) { q optedIn ?r. }.
        features = pattern(?r,?t) { ?w { author ?r; topic ?t }. }.
        one = snapshot(g, incremental:true).
        other = snapshot(g, incremental:true).
        ok = watch(one, users).
        bad = rankCards(cards(ok,q),watch(other, features),[logic]).
    "#,
    );
    failure(
        invoke(dir, &program, &["run", "--checked"]),
        "another snapshot",
    );
    let ty = put(
        dir,
        "invalid.ebo",
        r#"
        :: = <urn:example:>.
        g = snapshot(load("./unavailable.ttl")).
        w = watch(remove(g,graph { a b c. }), pattern(?r) { q optedIn ?r. }).
    "#,
    );
    failure(invoke(dir, &ty, &["run", "--checked"]), "J001");
    let out = invoke(dir, &ty, &["check", "--json"]);
    assert!(!out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["diagnostics"][0]["code"],
        "J001"
    );
    let valid = put(
        dir,
        "param.ebo",
        r#"
        :: = <urn:example:>.
        make(flag) = snapshot(graph { q optedIn bo. }, incremental: flag).
        chosen = watch(make(true), pattern(?r){ q optedIn ?r. }).
    "#,
    );
    assert_eq!(
        report(dir, &valid, &["run", "--checked", "--json"])["values"]["chosen"]["keys"],
        json!([["urn:example:bo"]])
    );
    failure(
        cli(&[
            "run",
            "--checked",
            "--live-ranker",
            "ranker.json",
            "--allow-backward",
            "urn:route",
            "live.ebo",
        ]),
        "requires --model",
    );
}

#[test]
fn an_open_roster_does_not_hide_a_decisive_local_failure() {
    let tmp = tempdir().unwrap();
    let d = tmp.path();
    let file = put(
        d,
        "partial.ebo",
        r#"
        :: = <urn:example:>.
        s = snapshot(graph { q { optedIn a, b }. a wrote p. b { wrote f,g }. }, incremental:true).
        works = pattern(?r,?w) { ?r wrote ?w. }.
        pool = pattern(?r) { q optedIn ?r. }.
        block = pattern(?r) { ?r employer lab. }.
        rule = (pool & atLeast(works,2,by:?r,distinct:?w)) - block.
        w = watch(s,rule).
        aReason = whyNot(w,r:a).
        bReason = whyNot(w,r:b).
        results = current(w).
        screen = cards(w,q).
    "#,
    );
    for result in ["results", "w", "bReason"] {
        failure(
            invoke(d, &file, &["run", "--checked", "--select", result]),
            "P004",
        );
    }
    failure(
        invoke(d, &file, &["run", "--checked", "--select", "screen"]),
        "incomplete exclusion",
    );
    let decisive = report(
        d,
        &file,
        &["run", "--checked", "--json", "--select", "aReason"],
    );
    assert_eq!(decisive["values"]["aReason"]["reason"]["count"], 1);
    let inspection = invoke(d, &file, &["run", "--json", "--select", "bReason"]);
    assert!(!inspection.status.success());
    let view: Value = serde_json::from_slice(&inspection.stdout).unwrap();
    assert_eq!(
        view["values"]["bReason"]["reason"]["missing"],
        json!(["urn:example:employer"])
    );
}

#[test]
fn journal_watch_needs_explicit_completeness_and_replays_rejections() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("journal");
    let path = dir.to_str().unwrap();
    let initial = read(&["db", "commit", "--journal", path, "0", "../review.ttl"]);
    let edit = put(
        tmp.path(),
        "edit.ebo",
        ":: = <https://example.org/review/>. b2 topic logic.",
    );
    read(&[
        "db",
        "patch",
        path,
        initial["id"].as_str().unwrap(),
        edit.to_str().unwrap(),
        "-",
        "--name",
        "removed",
    ]);
    let mut args = vec![
        "db", "watch", path, "live.ebo", "allowed", "--verify", "--infer", "subclass",
    ];
    let uncertain = cli(&args);
    assert!(!uncertain.status.success());
    let open: Value = serde_json::from_slice(&uncertain.stdout).unwrap();
    assert_eq!(open["revisions"][0]["watch"]["incomplete"], true);
    args.extend([
        "--complete",
        "https://example.org/review/author",
        "--complete",
        "https://example.org/review/employer",
    ]);
    let history = read(&args);
    let start = &history["revisions"][0]["watch"];
    let after = &history["revisions"][1]["watch"];
    assert_eq!(start["keys"].as_array().unwrap().len(), 2);
    assert_eq!(after["keys"], json!([[ELI]]));
    assert_eq!(after["maintenance"]["evaluated"], 1);
    assert_eq!(after["rejected"][0]["reason"]["count"], 1);
    assert_eq!(history["revisions"][1]["verified"], true);
}

#[test]
fn proof_only_score_only_noop_and_empty_edits_are_independent() {
    let tmp = tempdir().unwrap();
    let src = put(
        tmp.path(),
        "independent.ebo",
        r#"
        :: = <https://example.org/review/>.
        g = graph { q optedIn bo. bo { wrote p, r }. p { author bo; topic graphs }. }.
        pool = pattern(?r) { q optedIn ?r. }.
        works = pattern(?r, ?w) { ?r wrote ?w. }.
        allowed = pool & atLeast(works, 2, by: ?r, distinct: ?w).
        features = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
        show(users, counts) = rankCards(cards(users, q), counts, [graphs, logic]).
        a = snapshot(g, incremental: true).
        b = add(a, graph { bo wrote r. }).
        c = add(b, graph { p topic logic. }).
        d = remove(c, graph { p topic unrelated. }).
        e = remove(d, graph { bo wrote p. }).
        wa = watch(a, allowed). fa = watch(a, features).
        wb = advance(wa, b). fb = advance(fa, b).
        wc = advance(wb, c). fc = advance(fb, c).
        wd = advance(wc, d). fd = advance(fc, d).
        we = advance(wd, e). fe = advance(fd, e).
        history = [show(wa, fa), show(wb, fb), show(wc, fc), show(wd, fd), show(we, fe)].
        "#,
    );
    let bo = "https://example.org/review/bo";
    let out = read(&[
        "app",
        "ui",
        "replay",
        src.to_str().unwrap(),
        "history",
        "--live-ranker",
        "ranker.json",
        Q,
        bo,
    ]);
    let frames = &out["frames"];
    assert_eq!(frames[1]["changes"]["evidenceChanged"], json!([[Q, bo]]));
    assert_eq!(frames[1]["changes"]["rescored"], json!([]));
    assert_eq!(frames[1]["rankWork"], json!({"evaluated":0, "reused":1}));
    assert_eq!(frames[2]["maintenance"]["evaluated"], 0);
    assert_eq!(frames[2]["changes"]["evidenceChanged"], json!([]));
    assert_eq!(frames[2]["changes"]["rescored"], json!([[Q, bo]]));
    assert_eq!(frames[2]["rankerInput"]["values"], json!([[1., 1.]]));
    // A journalled no-op can be a new occurrence of an unchanged answer.
    assert_eq!(
        frames[2]["display"]["handles"],
        frames[3]["display"]["handles"]
    );
    assert_eq!(
        frames[2]["display"]["render"]["base"],
        frames[3]["display"]["render"]["base"]
    );
    for field in ["evidenceChanged", "rescored", "moved", "added", "removed"] {
        assert_eq!(frames[3]["changes"][field], json!([]));
    }
    assert_eq!(frames[3]["rankWork"]["evaluated"], 0);
    assert_eq!(frames[3]["display"]["state"]["selected"], json!([Q, bo]));
    assert_eq!(frames[4]["display"]["render"]["items"], json!([]));
    assert!(frames[4]["rankerInput"].is_null());
    assert!(frames[4]["display"]["state"]["selected"].is_null());
    assert!(
        frames
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["verified"] == true)
    );
}

#[test]
fn live_models_keep_the_host_contract_and_never_score_a_partial_roster() {
    let tmp = tempdir().unwrap();
    let original: Value =
        serde_json::from_str(&fs::read_to_string(example("ui/ranker.json")).unwrap()).unwrap();
    let replay = |model: &Value| {
        let file = put(tmp.path(), "model.json", &model.to_string());
        cli(&[
            "app",
            "ui",
            "replay",
            "live.ebo",
            "history",
            "--live-ranker",
            file.to_str().unwrap(),
        ])
    };
    let mut masked = original.clone();
    masked["expected"]["mask"][0] = json!(false);
    failure(replay(&masked), "unmasked");
    let mut separate = original.clone();
    separate["choiceScope"] = json!("perRow");
    separate["multipliers"] = json!([1, 1]);
    failure(replay(&separate), "shared draw");
    let mut limited = original.clone();
    limited["expected"]["axes"][0][0] = json!("https://example.org/review/ann");
    let response: Value = serde_json::from_str(&success(replay(&limited))).unwrap();
    let frames = &response["frames"];
    let first = &frames[0]["display"]["render"];
    assert!(first["ranking"].as_str().unwrap().contains("allowlist"));
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert!(
        first["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["score"].is_null())
    );
    assert!(frames[0]["rankerInput"].is_null());
    assert_eq!(frames[2]["rankerInput"]["axes"][0], json!([ELI]));
    let mut swapped = original.clone();
    swapped["expected"]["axes"][1]
        .as_array_mut()
        .unwrap()
        .reverse();
    let response: Value = serde_json::from_str(&success(replay(&swapped))).unwrap();
    for frame in response["frames"].as_array().unwrap() {
        assert!(frame["rankerInput"].is_null());
        assert!(
            frame["display"]["render"]["ranking"]
                .as_str()
                .unwrap()
                .contains("key order")
        );
    }
    let no_model = read(&["app", "ui", "replay", "live.ebo", "history"]);
    assert_eq!(
        no_model["frames"][0]["display"]["render"]["items"],
        first["items"]
    );
}

#[test]
fn live_action_trace_separates_ranking_from_authority_and_journal_identity() {
    let run = |rank: bool, allow: bool| {
        let mut args = vec![
            "app",
            "ui",
            "trace",
            "../review.ttl",
            "live.ebo",
            "allowed",
            "live-trace.json",
        ];
        if rank {
            args.extend(["--live-ranker", "ranker.json", "--features", "features"]);
        }
        if allow {
            for id in ["first", "second", "third", "fourth"] {
                args.extend(["--permit", id]);
            }
        }
        read(&args)
    };
    let trace = run(true, true);
    let plain = run(false, true);
    let denied = run(true, false);
    assert_eq!(trace["head"], plain["head"]);
    assert_eq!(trace["sequence"], 5);
    assert_eq!(denied["sequence"], 4);
    assert_eq!(
        trace["assertions"]
            .as_str()
            .unwrap()
            .matches("/assigned>")
            .count(),
        1
    );
    let steps = &trace["steps"];
    for (i, why) in [
        (5, "still eligible"),
        (10, "found 1"),
        (16, "excluded by colleague"),
    ] {
        let result = &steps[i]["event"]["result"];
        assert_eq!(result["status"], "refused");
        assert!(result["reason"].as_str().unwrap().contains(why));
    }
    let bo = json!([Q, "https://example.org/review/bo"]);
    assert_eq!(steps[4]["display"]["state"]["pending"]["first"], bo);
    assert_eq!(steps[4]["display"]["state"]["selected"], bo);
    assert_eq!(steps[4]["display"]["state"]["focus"], bo);
    assert_eq!(steps[4]["changes"]["rescored"], json!([bo]));
    assert_eq!(steps[4]["changes"]["evidenceChanged"], json!([bo]));
    assert_eq!(steps[9]["display"]["state"]["pending"]["second"], bo);
    assert!(steps[9]["display"]["state"]["selected"].is_null());
    assert_eq!(steps[21]["event"]["result"]["status"], "committed");
    assert_eq!(steps[21]["event"]["result"], steps[23]["event"]["result"]);
    assert_eq!(denied["steps"][21]["event"]["result"]["status"], "refused");
    assert_eq!(trace["revisions"].as_array().unwrap().len(), 6);
    for (i, step) in steps.as_array().unwrap().iter().enumerate() {
        assert_eq!(step["event"], plain["steps"][i]["event"]);
        let revision = &trace["revisions"][step["sequence"].as_u64().unwrap() as usize];
        assert_eq!(revision["revision"], step["display"]["render"]["base"]);
        assert_eq!(step["verified"], true);
    }
    assert_eq!(
        trace["revisions"][4]["rankerInput"]["axes"][0],
        json!([ELI])
    );
    assert_eq!(
        trace["revisions"][5]["rankWork"],
        json!({"evaluated":0,"reused":1})
    );
    failure(
        cli(&[
            "app",
            "ui",
            "trace",
            "../review.ttl",
            "live.ebo",
            "allowed",
            "live-trace.json",
            "--live-ranker",
            "ranker.json",
        ]),
        "--features",
    );
}
