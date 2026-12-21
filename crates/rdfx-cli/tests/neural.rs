mod common;
use common::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

const ROUTE: &str = "https://example.org/review/backward7";
const BO: &str = "https://example.org/review/bo";
const PRED: &str = "https://example.org/review/employer";
const WEST: &str = "https://example.org/review/west";
fn cmd(cwd: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
fn request(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&success(cmd(dir, args, &[]))).unwrap()
}
fn source(name: &str) -> Value {
    let dir = tempdir().unwrap();
    report(
        dir.path(),
        &example(&format!("neural/{name}.rdfx")),
        &["run", "--checked", "--json"],
    )["values"]
        .take()
}
#[test]
fn language_distinguishes_forward_training_and_joint_choice() {
    let v = source("routing");
    assert_eq!(v["full"], v["restored"]);
    assert_eq!(v["back"], json!([1, 9]));
    let v = source("backward");
    assert_eq!(v["forwardAnswers"][0], v["forwardAnswers"][1]);
    assert_eq!(v["backwardAnswers"], json!([[1., 1., 1.], [0., 0., 0.]]));
    assert_eq!(v["comparison"]["accepted"], false);
    assert_eq!(v["comparison"]["forwardEqual"], true);
    assert_eq!(v["comparison"]["gradientsEqual"], false);
    let v = source("shared-choice");
    assert_eq!(v["oneCall"], json!(["1/2", "1/2"]));
    assert_eq!(v["twoCalls"], json!([0, "1/2"]));
    assert_eq!(v["correlation"], v["twoCalls"]);
    assert_eq!(v["sharedSlope"], 1.);
    assert_eq!(v["freshSlope"], 0.);
    let v = source("attention");
    assert_eq!(v["equalMass"], 5.);
    assert_eq!(v["moreLeft"], 3.5);
    let v = source("stable");
    assert_eq!(v["result"], json!([1000. + 2f64.ln(), 5.]));
    let v = source("rounding");
    assert_eq!(v["decoded"], 0.5);
    assert!((v["shifted"].as_f64().unwrap() - 1. / 3.).abs() < 1e-12);
    let v = source("top-two");
    assert_eq!(v["x"], "1/2");
    assert_eq!(v["y"], 0);
}

#[test]
fn derivative_and_route_checks_apply_to_new_programs() {
    let d = tempdir().unwrap();
    let file = put(
        d.path(),
        "program.rdfx",
        r#"
        f(x)=log(exp(x*x))+2*x+1.
        rhs(x)=(x+1)*(x+1).
        xs=[-2,-1,0,1,2].
        grad=map(gradient(f),xs).
        test=checkTraining(rhs,rhs,xs).
        dx=gradient(x => dot([x,x*x],[2,3]))(2).
        mult(k)=x => x*k.
        ys=map(mult(2),xs).
        summed=scatterAdd([2,5,7],[0,0,2],size:4).
        single=expectation(uniform([1,2,3]),x=>x*x).
    "#,
    );
    let v = &report(d.path(), &file, &["run", "--checked", "--json"])["values"];
    for (g, expected) in v["grad"]
        .as_array()
        .unwrap()
        .iter()
        .zip([-2., 0., 2., 4., 6.])
    {
        assert!((g.as_f64().unwrap() - expected).abs() < 1e-12);
    }
    assert_eq!(v["test"]["accepted"], true);
    assert_eq!(v["dx"], 14.);
    assert_eq!(v["ys"], json!([-4, -2, 0, 2, 4]));
    assert_eq!(v["summed"], json!([7, 0, 7, 0]));
    assert_eq!(v["single"], "14/3");
    for (source, diagnostic) in [
        ("v=exp(1000).", "nonfinite"),
        ("v=log(0).", "positive argument"),
        ("v=gradient(x=>max(x,0))(0).", "tie"),
        ("v=gradient(gradient(x=>x))(1).", "unsupported inputs"),
        ("v=gradient(x=>gradient(y=>x*y)(1))(1).", "nested gradients"),
        ("v=gradient(x=>x)(Float32(1)).", "requires Float64"),
        ("v=gather([1],[1]).", "out of bounds"),
        (
            "v=gather([[scatterAdd([],[],size:1025)]],scatterAdd([],[],size:1025)).",
            "gather exceeds element budget",
        ),
        ("v=scatterAdd([4],[1],size:1).", "out of bounds"),
        ("v=scatterAdd([4,3],[1],size:2).", "each incoming"),
        ("v=scatterAdd([4],[1]).", "requires size"),
        ("v=uniform([]).", "unsupported inputs"),
        ("v=Float32(1)+Float64(2).", "mixed floating"),
        ("v=mean([]).", "empty"),
        ("v=topByScore(shard([1],[2]),2).", "more scores"),
    ] {
        let path = put(d.path(), "bad.rdfx", source);
        failure(invoke(d.path(), &path, &["run"]), diagnostic);
    }
}

#[test]
fn ipc_matches_in_process_and_the_raw_packet_has_strict_boundaries() {
    let dir = example("neural");
    let packed = cmd(&dir, &["neural", "pack", "frame.rdfx"], &[]);
    assert!(packed.status.success() && packed.stderr.is_empty());
    let bytes = packed.stdout;
    assert!(bytes.starts_with(b"RDFXNN1\n"));
    let info: Value =
        serde_json::from_str(&success(cmd(&dir, &["neural", "inspect"], &bytes))).unwrap();
    assert_eq!(info["totalBytes"], bytes.len());
    assert_eq!(info["traffic"]["payloadBytes"], 32);
    let mut bad = bytes.clone();
    bad.push(0);
    failure(cmd(&dir, &["neural", "inspect"], &bad), "trailing");
    failure(
        cmd(&dir, &["neural", "inspect"], &bytes[..bytes.len() - 1]),
        "N005",
    );
    let mut results = vec![];
    for op in ["run", "exchange"] {
        let out = request(&dir, &["neural", op, "scorer.json", "frame.rdfx"]);
        assert_eq!(out["backward"], Value::Null);
        assert_eq!(out["packets"].as_array().unwrap().len(), 2);
        let v = request(
            &dir,
            &[
                "neural",
                op,
                "scorer.json",
                "frame.rdfx",
                "--allow-backward",
                ROUTE,
                "--incoming",
                "incoming.json",
            ],
        );
        assert_eq!(v["maxAbsoluteError"], 0.);
        assert_eq!(v["assertionsAdded"], 0);
        assert_eq!(v["scores"], json!([5., 3., 3., 3.]));
        assert_eq!(v["backward"]["pooled"], json!([1., 9.]));
        assert_eq!(v["backward"]["parameters"], json!([10., 11., 10.]));
        assert_eq!(
            v["backward"]["featureRows"],
            json!([[1., 2.], [2., 4.], [3., 6.], [4., 8.]])
        );
        assert_eq!(v["packets"].as_array().unwrap().len(), 5);
        assert_eq!(v["traffic"]["payloadBytes"], 108);
        assert_eq!(v["traffic"]["framingBytes"], 240);
        assert!(v["latencyNs"].as_u64().unwrap() > 0);
        results.push(v);
    }
    assert_eq!(results[0]["transport"], "inProcess");
    assert_eq!(results[1]["transport"], "childProcess");
    for k in [
        "modelId",
        "scores",
        "traffic",
        "totalBytes",
        "route",
        "backward",
    ] {
        assert_eq!(results[0][k], results[1][k]);
    }
    failure(
        cmd(
            &dir,
            &[
                "neural",
                "exchange",
                "scorer.json",
                "frame.rdfx",
                "--allow-backward",
                "urn:bad",
                "--incoming",
                "incoming.json",
            ],
            &[],
        ),
        "N004",
    );
    let att = request(&dir, &["neural", "attention", "pool.json"]);
    assert_eq!(att["active"], 3);
    assert_eq!(att["gradients"][3]["logit"], 0.);
}

#[test]
fn proposal_is_inert_until_a_matching_approval_and_is_consumable_once() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    put(dir, "base.rdfx", "<urn:initial> <urn:a> <urn:b>.");
    let base = request(dir, &["store", "init", "journal", "base.rdfx"]);
    let snapshot = format!("urn:rdfx:revision:{}", base["id"].as_str().unwrap());
    let src = fs::read_to_string(example("neural/frame.rdfx"))
        .unwrap()
        .replace("nn::snapshot s7", &format!("nn::snapshot <{snapshot}>"));
    put(dir, "input.rdfx", &src);
    let mut contract: Value =
        serde_json::from_str(&fs::read_to_string(example("neural/scorer.json")).unwrap()).unwrap();
    contract["expected"]["snapshot"] = json!(snapshot);
    put(dir, "model.json", &contract.to_string());
    let p = request(
        dir,
        &[
            "neural",
            "propose",
            "model.json",
            "input.rdfx",
            BO,
            PRED,
            WEST,
            "--json",
        ],
    );
    let suggestion = put(dir, "proposal.rdfx", p["rdfx"].as_str().unwrap());
    let evidence = success(invoke(dir, &suggestion, &["export", "--format", "trig"]));
    assert!(evidence.contains("reifies"));
    assert!(
        !evidence
            .lines()
            .any(|l| l.starts_with(&format!("<{BO}> <{PRED}>")))
    );
    assert_eq!(base, request(dir, &["store", "head", "journal"]));
    let id = p["id"].as_str().unwrap();
    let apply = |o: &str, hash: &str| {
        cmd(
            dir,
            &[
                "neural",
                "accept",
                "journal",
                "model.json",
                "input.rdfx",
                BO,
                PRED,
                o,
                "--approve",
                hash,
            ],
            &[],
        )
    };
    failure(apply(WEST, "unknown"), "N004");
    failure(apply("urn:other", id), "N004");
    assert_eq!(base, request(dir, &["store", "head", "journal"]));
    let out: Value = serde_json::from_str(&success(apply(WEST, id))).unwrap();
    assert_eq!(out["sequence"], 1);
    assert_eq!(out["triples"], 2);
    let accepted = success(cmd(dir, &["store", "show", "journal"], &[]));
    assert!(accepted.contains(&format!("<{BO}> <{PRED}> <{WEST}>")));
    failure(apply(WEST, id), "stale");
    assert_eq!(request(dir, &["store", "head", "journal"])["id"], out["id"]);
}

#[test]
fn a_program_can_observe_the_frame_without_receiving_model_or_route_authority() {
    let dir = example("neural");
    let inert = request(
        &dir,
        &[
            "run",
            "--checked",
            "--json",
            "--select",
            "input",
            "messages.rdfx",
        ],
    );
    assert_eq!(inert["values"]["input"]["header"]["role"], "features");
    failure(
        cmd(
            &dir,
            &["run", "--checked", "--select", "scores", "messages.rdfx"],
            &[],
        ),
        "--model",
    );
    let y = request(
        &dir,
        &[
            "run",
            "--checked",
            "--json",
            "--select",
            "scores",
            "--model",
            "scorer.json",
            "messages.rdfx",
        ],
    );
    assert_eq!(y["values"]["scores"], json!([[5.], [3.], [3.], [3.]]));
    failure(
        cmd(
            &dir,
            &[
                "run",
                "--checked",
                "--model",
                "scorer.json",
                "messages.rdfx",
            ],
            &[],
        ),
        "--allow-backward",
    );
    let v = &request(
        &dir,
        &[
            "run",
            "--checked",
            "--json",
            "--model",
            "scorer.json",
            "--allow-backward",
            ROUTE,
            "messages.rdfx",
        ],
    )["values"];
    assert_eq!(v["scores"], y["values"]["scores"]);
    assert_eq!(v["dx"], json!([[1., 2.], [2., 4.], [3., 6.], [4., 8.]]));
    assert_eq!(v["dw"], json!([[10., 11., 10.]]));
    assert_eq!(v["assertions"]["keys"], json!([]));
    let temp = tempdir().unwrap();
    let wrong = fs::read_to_string(dir.join("messages.rdfx"))
        .unwrap()
        .replace("keys(prediction)", "keys(input)");
    put(
        temp.path(),
        "frame.rdfx",
        &fs::read_to_string(dir.join("frame.rdfx")).unwrap(),
    );
    let file = put(temp.path(), "test.rdfx", &wrong);
    failure(
        invoke(
            &dir,
            &file,
            &[
                "run",
                "--checked",
                "--model",
                "scorer.json",
                "--allow-backward",
                ROUTE,
            ],
        ),
        "ordered keys",
    );
}
