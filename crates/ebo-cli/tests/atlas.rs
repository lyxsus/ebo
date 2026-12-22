//! Treat Atlas as a downstream application. Every test copies source and
//! lockfiles only, then exercises the public CLI from outside the project.
#[allow(dead_code)]
mod common;
use common::{failure, put, success};
use serde_json::{Value as Json, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const MAIN: &str = "atlas/main.ebo";
const APP: &str = "atlas-consumer/main.ebo";
const BO: &str = "https://atlas.example/bo";
const ELI: &str = "https://atlas.example/eli";
const Q: &str = "https://atlas.example/q";
const FLAGS: &[&str] = &["run", "--checked", "--locked", "--offline", "--json"];

fn copy(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for item in fs::read_dir(src).unwrap() {
        let item = item.unwrap();
        let name = item.file_name();
        let path = item.path();
        if name == ".ebo" || name == "trained.ebo" {
            continue;
        }
        if path.is_dir() {
            copy(&path, &dst.join(name))
        } else if path.extension().is_some_and(|x| x == "ebo" || x == "jsonl") {
            fs::copy(path, dst.join(name)).unwrap();
        }
    }
}
fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ebo"));
    cmd.current_dir(dir).args(args);
    cmd
}
fn run(dir: &Path, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}
fn read(dir: &Path, args: &[&str]) -> Json {
    serde_json::from_str(&success(run(dir, args))).unwrap()
}
fn select(dir: &Path, name: &str) -> Json {
    let mut args = FLAGS.to_vec();
    args.extend(["--select", name, MAIN]);
    read(dir, &args)["values"][name].take()
}
fn bootstrap(dir: &Path, file: &str) {
    let lock = dir.join(file).with_file_name("package.lock.ebo");
    let old = fs::read(&lock).unwrap();
    let result = run(dir, &["package", "fetch", "--offline", "--locked", file]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(old, fs::read(lock).unwrap())
}
fn project() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration");
    for app in ["atlas", "atlas-consumer"] {
        copy(&base.join(app), &root.path().join(app))
    }
    assert!(!root.path().join("atlas/.ebo").exists());
    bootstrap(root.path(), MAIN);
    root
}
fn near(value: &Json, target: f64) {
    assert!(
        (value.as_f64().unwrap() - target).abs() < 1e-12,
        "{value} vs {target}"
    )
}
fn check_scores(tensor: &Json) {
    assert_eq!(tensor["axes"][0]["keys"], json!([BO, ELI]));
    near(&tensor["preview"][0], 0.31811329558660206);
    near(&tensor["preview"][1], -0.17188434843325706)
}

#[test]
fn rdf_to_checked_models_and_independent_offline_consumer() {
    let temp = project();
    let d = temp.path();
    let report = read(d, &[FLAGS, &[MAIN]].concat());
    let v = &report["values"];
    assert_eq!(v["asserted"]["triples"], 76);
    assert_eq!(v["asserted"]["blank_nodes"], 4);
    assert_eq!(v["assertedScientists"]["keys"].as_array().unwrap().len(), 3);
    assert_eq!(v["inferredScientists"]["keys"].as_array().unwrap().len(), 5);
    assert_eq!(v["shortlist"]["keys"], json!([[BO], [ELI]]));
    assert_eq!(
        v["inputs"]["preview"],
        json!([2., 0., 2., 1., 1., 1., 1., 2.])
    );
    assert_eq!(v["labels"]["preview"], json!([1., 1., -1., -1.]));
    assert_eq!(v["observed"]["preview"], json!([true, true, true, false]));
    assert_eq!(v["raw"]["cells"][3]["status"], "absent");
    assert_eq!(v["prepared"]["preview"], json!([2., 1., 2., 2.]));
    assert_eq!(v["workPairs"]["keys"].as_array().unwrap().len(), 7);
    assert_eq!(v["workPairs"]["witness_count"], 9);
    let why = &report["observations"];
    assert_eq!(why[0]["selected"], json!([BO]));
    assert!(why[0]["witnesses"].to_string().contains("Fellow"));
    assert_eq!(why[1]["reason"]["kind"], "insufficient_count");
    assert_eq!(why[1]["reason"]["count"], 1);
    assert_eq!(why[2]["reason"]["kind"], "excluded");
    assert!(
        why[2]["reason"]["witnesses"]
            .to_string()
            .contains("https://atlas.example/lab")
    );
    assert!(report["checks"].as_array().unwrap().iter().any(|c| {
        c["reason"]
            .as_str()
            .unwrap()
            .contains("checked call signature")
    }));
    for (i, x) in [1., 0.6236281636123089, 0.4068942461054361]
        .into_iter()
        .enumerate()
    {
        near(&v["losses"][i], x)
    }
    assert_eq!(v["weights"], v["resumedWeights"]);
    assert_eq!(v["stepOne"]["pin"], v["stepTwo"]["pin"]);
    assert_eq!(v["stepTwo"]["step"], 2);
    assert_eq!(v["strictWins"], json!([true, false, false]));
    check_scores(&v["predictions"]);
    check_scores(&v["reloaded"]);
    assert_eq!(v["winner"], json!([BO]));
    assert_eq!(v["stale"]["accepted"], false);
    assert_eq!(v["stale"]["eligible"], false);
    let alternate = select(d, "alternatives::uninterrupted");
    assert_ne!(alternate, v["weights"]);
    assert_eq!(alternate, select(d, "alternatives::resumed"));
    assert_eq!(select(d, "alternatives::empty"), json!([]));

    let model = read(
        d,
        &[
            "model",
            "inspect",
            "--offline",
            "--locked",
            MAIN,
            "artifact",
        ],
    );
    let m = &model["metadata"];
    assert_eq!(m["bytes"], 48);
    assert_eq!(m["contract"]["record"]["missing"]["record"]["workload"], 2);
    let provenance = &m["provenance"]["record"];
    for label in ["training", "trainingCode", "trainingData", "policy"] {
        assert_eq!(provenance[label].as_str().unwrap().len(), 64, "{label}");
    }
    let export = ["model", "export", "--locked", "--offline", MAIN, "artifact"];
    let artifact = success(run(d, &export));
    assert_eq!(
        artifact,
        success(run(project().path(), &export)),
        "relocating the project changed its artifact"
    );
    put(d, "atlas-consumer/trained.ebo", &artifact);
    bootstrap(d, APP);
    // There is no history module in the consumer's dependency closure.
    fs::write(d.join("atlas/data/history.ebo"), "broken intentionally").unwrap();
    let imported = read(d, &[FLAGS, &[APP]].concat());
    let v = &imported["values"];
    check_scores(&v["scores"]);
    assert_eq!(v["winner"], json!([BO]));
    assert_eq!(v["alternate"], json!(["https://atlas.example/cy"]));

    let src = fs::read_to_string(d.join(APP)).unwrap();
    put(d, APP, &src.replace("defaults::missing", "0"));
    failure(run(d, &[FLAGS, &[APP]].concat()), "contract");
    put(d, APP, &src);
    let mut bad = artifact.into_bytes();
    let offset = bad.len() / 2;
    bad[offset] = if bad[offset] == b'A' { b'B' } else { b'A' };
    fs::write(d.join("atlas-consumer/trained.ebo"), bad).unwrap();
    failure(run(d, &[FLAGS, &[APP]].concat()), "checksum");
    put(d, "atlas/vendor/policy/lib.ebo", "pub conflicts = 1.");
    let err = run(d, &[FLAGS, &[MAIN]].concat());
    assert!(
        !err.status.success() && String::from_utf8_lossy(&err.stderr).contains("policy"),
        "{err:?}"
    );
}
#[test]
fn exact_replay_reuses_only_numerical_results_and_preserves_logical_actions() {
    let temp = project();
    let d = temp.path();
    let optimized = select(d, "timeline");
    let direct = read(
        d,
        &[FLAGS, &["--reference", "--select", "timeline", MAIN]].concat(),
    );
    let reference = &direct["values"]["timeline"];
    assert_eq!(optimized.as_array().unwrap().len(), 7);
    let rows = [(7, 9), (7, 8), (7, 9), (7, 9), (7, 9), (6, 8), (6, 7)];
    let calls = [1, 0, 0, 1, 1, 1, 0];
    for (index, (pairs, witnesses)) in rows.into_iter().enumerate() {
        let obs = &optimized[index];
        let expected = &reference[index];
        assert_eq!(obs["pairs"]["keys"].as_array().unwrap().len(), pairs);
        assert_eq!(obs["pairs"]["witness_count"], witnesses);
        assert_eq!(obs["execution"]["calls"], calls[index]);
        assert_eq!(obs["execution"]["reuse"]["status"], "established");
        assert_eq!(expected["execution"]["calls"], 1);
        for (key, value) in expected.as_object().unwrap() {
            if key != "execution" {
                assert_eq!(value, &obs[key], "mismatch at {index} in {key}")
            }
        }
    }
    assert_eq!(optimized[3]["leaders"], json!([ELI]));
    near(
        &optimized[3]["cards"]["items"][0]["score"],
        0.6729183309435285,
    );
    assert_eq!(optimized[4]["leaders"], json!([BO, ELI]));
    for i in [5, 6] {
        assert_eq!(optimized[i]["leaders"], json!([ELI]));
    }
    let frames = &read(
        d,
        &[
            "app",
            "ui",
            "replay",
            "--locked",
            "--offline",
            MAIN,
            "timeline",
            Q,
            BO,
        ],
    )["frames"];
    for (n, f) in frames.as_array().unwrap().iter().enumerate() {
        assert_eq!(f["verified"], true);
        assert_eq!(f["directVerified"], true);
        if n < 5 {
            for field in ["focus", "selected"] {
                assert_eq!(f["display"]["state"][field], json!([Q, BO]));
            }
            assert_eq!(f["display"]["handles"], frames[0]["display"]["handles"]);
        } else {
            assert!(f["display"]["state"]["selected"].is_null())
        }
    }
    assert_eq!(frames[1]["changes"]["evidenceChanged"], json!([[Q, BO]]));
    assert_eq!(frames[1]["changes"]["rescored"], json!([]));
    assert_eq!(frames[3]["changes"]["rescored"], json!([[Q, ELI]]));
    assert_eq!(frames[0]["details"][1]["fields"]["observed"], false);
    assert_eq!(frames[3]["details"][1]["fields"]["observed"], true);
    assert_eq!(frames[3]["details"][1]["fields"]["workload"], 0.);
    assert!(
        frames[0]["details"][1]["fields"]["workProof"]["source"]
            .as_str()
            .unwrap()
            .contains("proven absence")
    );
    assert!(
        frames[0]["details"][0]["fields"]["employers"]
            .to_string()
            .contains("London")
    );
    let html = success(run(
        d,
        &[
            "app",
            "ui",
            "replay",
            "--html",
            "--offline",
            "--locked",
            MAIN,
            "timeline",
            Q,
            BO,
        ],
    ));
    assert!(!html.contains("{{EBO_TRACE}}"));
    assert!(html.contains("workloadSource") && html.contains("Learning over knowledge graphs"));

    let events = command(
        d,
        &[
            "app",
            "ui",
            "play",
            "--locked",
            "--offline",
            MAIN,
            "timeline",
            "--permit",
            "bo",
            "--permit",
            "eli",
        ],
    )
    .stdin(Stdio::from(
        fs::File::open(d.join("atlas/demo.jsonl")).unwrap(),
    ))
    .output()
    .unwrap();
    let output: Vec<Json> = success(events)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(output.len(), 20);
    assert_eq!(
        output[6]["display"]["state"]["pending"]["bo"],
        json!([Q, BO])
    );
    assert_eq!(output[6]["display"]["state"]["focus"], json!([Q, BO]));
    assert_eq!(output[9]["event"]["stale"], true);
    assert_eq!(output[9]["event"]["eligible"], false);
    assert_eq!(output[12]["event"]["status"], "refused");
    assert_eq!(output[13]["event"]["status"], "cancelled");
    assert_eq!(output[14]["receipts"], 0);
    assert_eq!(output[15]["event"]["status"], "recorded");
    assert_eq!(output[16]["event"]["status"], "replayed");
    assert_eq!(
        output[15]["event"]["receipt"],
        output[16]["event"]["receipt"]
    );
    assert_eq!(output[17]["event"]["status"], "refused");
    assert_eq!(output.last().unwrap()["receipts"], 1);
}
#[test]
fn only_the_unknown_observation_suspends_and_authorized_replies_are_replayable() {
    let tmp = project();
    let d = tmp.path();
    assert_eq!(select(d, "pending::local"), 1.);
    let raw = select(d, "pending::unresolved");
    assert_eq!(raw["cells"][3]["status"], "unknown");
    assert!(raw["cells"][3]["value"].is_null());
    let flags = &["--locked", "--offline"][..];
    let start = read(
        d,
        &[
            &["app", "session", "start"],
            flags,
            &[MAIN, "pending::decision", "review", "initial"],
        ]
        .concat(),
    );
    let pending = &start["pending"];
    assert_eq!(pending["contract"], json!({"dtype":"Float64","shape":[]}));
    assert_eq!(pending["payload"]["row"], ELI);
    assert_eq!(
        pending["payload"]["field"],
        "https://atlas.example/workload"
    );
    assert_eq!(pending["channel"], "workload");
    for (i, winners) in [json!([ELI]), json!([BO, ELI]), json!([BO])]
        .into_iter()
        .enumerate()
    {
        let output = format!("workload-{i}");
        put(
            d,
            "reply",
            &json!({"id":pending["id"],"value":i}).to_string(),
        );
        let args = |channel| {
            [
                &["app", "session", "resume"],
                flags,
                &[MAIN, "initial", "reply", &output, "--permit", channel],
            ]
            .concat()
        };
        failure(run(d, &args("other")), "denied");
        let end = read(d, &args("workload"));
        assert_eq!(
            end,
            read(
                d,
                &[&["app", "session", "replay"], flags, &[MAIN, &output]].concat()
            )
        );
        assert_eq!(end["receipts"].as_array().unwrap().len(), 1);
        let ids = end["result"]["record"]["leaders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["iri"].clone())
            .collect::<Vec<_>>();
        assert_eq!(Json::Array(ids), winners);
    }
    let data = d.join("atlas/data/research.ebo");
    let src = fs::read_to_string(&data).unwrap();
    fs::write(data, src.replace("bo: Fellow", "bo: Researcher")).unwrap();
    failure(
        run(
            d,
            &[&["app", "session", "replay"], flags, &[MAIN, "workload-0"]].concat(),
        ),
        "stale checkpoint",
    );
}
#[test]
fn eligibility_and_score_reuse_have_independent_obligations() {
    let temp = project();
    let d = temp.path();
    let app = fs::read_to_string(d.join(MAIN)).unwrap();
    let reason = select(d, "controls::authorReason");
    assert_eq!(reason["reason"]["kind"], "excluded");
    assert!(
        reason["reason"]["witnesses"]
            .to_string()
            .contains("https://atlas.example/ada")
    );
    let numeric = select(d, "controls::numeric");
    assert_eq!(numeric["packed"], true);
    for (i, name) in ["first", "second"].into_iter().enumerate() {
        assert_eq!(
            numeric["gradient"][name]["weights"],
            numeric["listGradient"][i][0]
        );
    }
    let audit = r#"
        other = project::neural::model.
        pass(p,x) = other::predict(p,x).
        base = other::score(weights, prepared, "decision").
        sameScore = other::score(weights, prepared, "decision").
        changedPolicy = other::score(weights, prepared, "new decision").
        changedModel = other::score(stepOne::params, prepared, "decision").
        opaque = keyedScores(pass, weights, prepared, context: "decision").
        report = [base::execution,sameScore::execution,changedPolicy::execution,changedModel::execution,opaque::execution].
    "#;
    put(d, MAIN, &format!("{app}\n{audit}"));
    let decisions = select(d, "report");
    for (i, calls) in [1, 0, 1, 1, 1].into_iter().enumerate() {
        assert_eq!(decisions[i]["calls"], calls)
    }
    assert_eq!(decisions[4]["reuse"]["status"], "unresolved");

    for (body, why) in [
        (
            "ranked = atlas::rank(controls::openConflicts, q, trained).",
            "incomplete",
        ),
        (
            "ranked = atlas::rank(snapshot(research, infer: subclass, complete: [::author, ::employer, ::optedIn, ::topic, rdf::type]), q, trained).",
            "unknown",
        ),
        (
            "ranked = modelBundle(weights, (fn: trained)).",
            "not portable",
        ),
        (
            "ranked = scoreCards(proofScreen::cards, predictions).",
            "different snapshot",
        ),
        (
            "ranked = sgd(stepOne, (first: (weights: weights::first::weights), missing: weights::second)).",
            "record",
        ),
        (
            "ranked = atlas::train(history::examples, (steps: 2, rate: 1 / 4, missing: 0)).",
            "differs from fitted training maximum",
        ),
        (
            "ranked = pipeline::reload(artifact, 0).",
            "incompatible model contract",
        ),
        (
            "bad: Float64[[::workload, ::unrelated],[::latentA, ::latentB]] = [[1,0],[0,1]]. ranked = pipeline::bind((first:(weights:bad),second:weights::second),2)(prepared).",
            "axis",
        ),
    ] {
        put(d, MAIN, &format!("{app}\n{body}"));
        let out = run(d, &[FLAGS, &["--select", "ranked", MAIN]].concat());
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{body} unexpectedly returned a result"
        );
        let msg = String::from_utf8(out.stderr).unwrap();
        assert!(msg.contains(why), "{body} expected {why} in {msg}");
    }
    put(
        d,
        MAIN,
        &format!(
            "{app}\nstaleDetails = [(cards: initialScreen::cards, details: proofScreen::details)]."
        ),
    );
    failure(
        run(
            d,
            &["app", "ui", "replay", "--locked", MAIN, "staleDetails"],
        ),
        "exact keys and snapshot",
    );
}

#[test]
fn a_decision_can_need_no_reply_a_bit_or_the_exact_workload() {
    let temp = project();
    let d = temp.path();
    // Even a normal run succeeds without a host if every completion agrees.
    assert_eq!(select(d, "pending::noLeader"), false);
    let flags = &["--locked", "--offline"][..];
    let start = |goal, path| {
        read(
            d,
            &[
                &["app", "session", "start"],
                flags,
                &[MAIN, goal, "trial", path],
            ]
            .concat(),
        )
    };
    let ahead = start("pending::strictlyAhead", "ahead");
    let tied = start("pending::tied", "tied");
    let bit = &ahead["pending"];
    let exact = &tied["pending"];
    assert_eq!(bit["channel"], "workloadIsZero");
    assert_eq!(bit["contract"], json!({"dtype":"Bool"}));
    let question = &bit["payload"]["record"];
    assert_eq!(question["row"]["iri"], ELI);
    assert_eq!(question["domain"], json!([0, 1, 2]));
    assert_eq!(question["snapshot"], exact["payload"]["snapshot"]);
    assert_eq!(exact["channel"], "workload");
    assert_eq!(exact["contract"], json!({"dtype":"Float64","shape":[]}));
    assert_ne!(bit["id"], exact["id"]);
    let resume = |from: &str, to: &str, request: &Json, value: Json, grant: &str| {
        put(
            d,
            "reply",
            &json!({"id":request["id"],"value":value}).to_string(),
        );
        run(
            d,
            &[
                &["app", "session", "resume"],
                flags,
                &[MAIN, from, "reply", to, "--permit", grant],
            ]
            .concat(),
        )
    };
    failure(
        resume("ahead", "denied", bit, json!(true), "workload"),
        "denied",
    );
    failure(
        resume("ahead", "wrong", bit, json!(0), "workloadIsZero"),
        "Bool",
    );
    for (from, cases) in [
        ("ahead", vec![(json!(true), true), (json!(false), false)]),
        (
            "tied",
            vec![(json!(0), false), (json!(1), true), (json!(2), false)],
        ),
    ] {
        let request = if from == "ahead" { bit } else { exact };
        for (answer, expected) in cases {
            let out = format!("{from}-{answer}");
            let result: Json = serde_json::from_str(&success(resume(
                from,
                &out,
                request,
                answer,
                request["channel"].as_str().unwrap(),
            )))
            .unwrap();
            assert_eq!(result["result"], expected);
            assert_eq!(result["receipts"].as_array().unwrap().len(), 1);
            assert_eq!(
                result,
                read(
                    d,
                    &[&["app", "session", "replay"], flags, &[MAIN, &out]].concat()
                )
            );
        }
    }
}
