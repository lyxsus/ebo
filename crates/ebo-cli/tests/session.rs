#![allow(dead_code)]
mod common;
use common::{example, failure, put, success};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["app", "session"])
        .args(args)
        .output()
        .unwrap()
}
fn state(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&success(run(dir, args))).unwrap()
}
fn start(dir: &Path) -> Value {
    state(dir, &["start", "main.ebo", "answer", "job-1", "start"])
}
fn reply(dir: &Path, s: &Value, v: Value) {
    put(
        dir,
        "reply",
        &json!({"id":s["pending"]["id"],"value":v}).to_string(),
    );
}
fn resume(dir: &Path, input: &str, out: &str, permit: &str) -> Output {
    run(
        dir,
        &[
            "resume", "main.ebo", input, "reply", out, "--permit", permit,
        ],
    )
}
fn accept(dir: &Path, input: &str, out: &str, permit: &str) -> Value {
    serde_json::from_str(&success(resume(dir, input, out, permit))).unwrap()
}

#[test]
fn rehydrate_demanded_bindings_and_check_live_grants() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let code = fs::read_to_string(example("training/session.ebo")).unwrap();
    let src = put(d, "main.ebo", &code);
    success(common::invoke(d, &src, &["check"]));
    failure(
        common::invoke(d, &src, &["run", "--select", "answer"]),
        "explicit session",
    );
    let a = start(d);
    assert_eq!(a["pending"]["channel"], "camera");
    assert_eq!(
        a["pending"]["contract"],
        json!({"dtype":"Float32","shape":[2]})
    );
    assert_eq!(a, state(d, &["inspect", "start"]));
    assert_eq!(a, state(d, &["replay", "main.ebo", "start"]));
    let other = state(d, &["start", "main.ebo", "answer", "job-2", "other"]);
    assert_ne!(other["pending"]["id"], a["pending"]["id"]);
    reply(d, &other, json!([1, 2]));
    failure(resume(d, "start", "next", "camera"), "stale");
    reply(d, &a, json!([1, 2, 3]));
    failure(resume(d, "start", "next", "camera"), "shape");
    reply(d, &a, json!([1.5, 2]));
    failure(resume(d, "start", "next", "human"), "denied");
    assert!(!d.join("next").exists());
    let b = accept(d, "start", "next", "camera");
    assert_eq!(b["pending"]["channel"], "human");
    assert_eq!(b["pending"]["payload"], 3.5);
    assert_eq!(b["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(accept(d, "next", "duplicate", "camera"), b);
    reply(d, &a, json!([1.0, 2]));
    failure(resume(d, "next", "end", "camera"), "conflicting");
    reply(d, &b, json!(false));
    failure(resume(d, "next", "end", "human"), "expected Int");
    reply(d, &b, json!(4));
    let c = accept(d, "next", "end", "human");
    assert_eq!(c["result"], json!([3.5, 4, 4]));
    assert_eq!(c["receipts"].as_array().unwrap().len(), 2);
    assert_eq!(c, state(d, &["replay", "main.ebo", "end"]));
    failure(
        resume(d, "next", "start", "human"),
        "cannot create checkpoint",
    );
    assert_eq!(a, state(d, &["inspect", "start"]));
    let mut tamper = c;
    tamper["receipts"][1]["value"] = json!(99);
    put(d, "fake", &tamper.to_string());
    failure(run(d, &["inspect", "fake"]), "integrity");
    tamper["grant"] = json!("human");
    put(d, "fake", &tamper.to_string());
    failure(run(d, &["inspect", "fake"]), "unknown field");
}

#[test]
fn request_identity_covers_dependency_edges_data_and_reply_prefix() {
    let root = tempfile::tempdir().unwrap();
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    for d in [&a, &b] {
        put(
            d,
            "main.ebo",
            r#"m = import("./dep.ebo"). answer = [m::ask(1),m::ask(2)]."#,
        );
        put(
            d,
            "dep.ebo",
            r#":: = <urn:t:>. g = snapshot(load("g.ttl")). n = count(match(g,pattern(?x){?x p v.})). ask(i) = observe("sensor", Int, n)."#,
        );
        put(d, "g.ttl", "<urn:t:s> <urn:t:p> <urn:t:v> .");
    }
    let first = start(&a);
    assert_eq!(first["pending"]["payload"], 1);
    fs::copy(a.join("start"), b.join("start")).unwrap();
    assert_eq!(first, state(&b, &["replay", "main.ebo", "start"]));
    reply(&b, &first, json!(8));
    let second = accept(&b, "start", "next", "sensor");
    assert_ne!(first["pending"]["id"], second["pending"]["id"]);
    reply(&b, &first, json!(9));
    let fork = accept(&b, "start", "fork", "sensor");
    assert_ne!(fork["pending"]["id"], second["pending"]["id"]);
    put(&b, "g.ttl", "<urn:t:z> <urn:t:p> <urn:t:v> .");
    failure(run(&b, &["replay", "main.ebo", "start"]), "stale");
    put(&b, "dep.ebo", "ask(i) = i.");
    failure(run(&b, &["replay", "main.ebo", "start"]), "import changed");
}

#[test]
fn payload_wire_and_explicit_types_are_checked_before_publication() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    put(
        d,
        "main.ebo",
        r#"answer = observe("x",Float32[1],UInt8[1,2])."#,
    );
    let a = start(d);
    assert_eq!(a["pending"]["payload"]["base64"], "AQI=");
    for (k, v) in [
        (
            "contract",
            json!({"dtype":"Int32","shape":[1],"base64":"AAAAAA=="}),
        ),
        (
            "nonfinite",
            json!({"dtype":"Float32","shape":[1],"base64":"AADAfw=="}),
        ),
    ] {
        reply(d, &a, v);
        failure(resume(d, "start", "end", "x"), k);
    }
    let v = json!({"dtype":"Float32","shape":[1],"base64":"AACAPw=="});
    reply(d, &a, v.clone());
    assert_eq!(accept(d, "start", "end", "x")["result"], v);
    put(
        d,
        "main.ebo",
        r#"answer = if(true, 42, observe("unused",Int))."#,
    );
    assert_eq!(
        state(d, &["start", "main.ebo", "answer", "job-1", "done"])["result"],
        42
    );
    put(d, "main.ebo", r#"answer = observe("x")."#);
    failure(
        run(d, &["start", "main.ebo", "answer", "job-1", "bad"]),
        "contract",
    );
}
#[test]
fn unresolved_feature_cell_can_be_resumed_but_denied_and_malformed_cells_cannot() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let code = fs::read_to_string(example("features/resume.ebo"))
        .unwrap()
        .replace("result =", "answer =");
    let entry = put(dir, "main.ebo", &code);
    let v = common::report(dir, &entry, &["run", "--json", "--select", "local"]);
    assert_eq!(v["values"]["local"], 30.0);
    let a = start(dir);
    let pending = &a["pending"];
    assert_eq!(pending["contract"], json!({"dtype":"Float32","shape":[]}));
    assert_eq!(pending["payload"]["field"], "https://example.org/salary");
    assert_eq!(pending["payload"]["row"], "https://example.org/bo");
    assert_eq!(pending["payload"]["status"], "unknown");
    reply(dir, &a, json!("4500"));
    failure(resume(dir, "start", "next", "payroll"), "numeric");
    reply(dir, &a, json!(4500));
    failure(resume(dir, "start", "next", "other"), "denied");
    let next = accept(dir, "start", "next", "payroll");
    assert_eq!(next, state(dir, &["replay", "main.ebo", "next"]));
    assert_eq!(next["result"]["tensor"]["shape"], json!([1, 2]));
    assert_eq!(next["receipts"].as_array().unwrap().len(), 1);
    let bad = code.replace("bo age 30.", r#"bo { age "bad"; salary 3 }."#);
    put(dir, "main.ebo", &bad);
    failure(
        run(dir, &["start", "main.ebo", "answer", "job-2", "bad"]),
        "invalid",
    );
    let denied = code.replace(
        "subjects(knowledge, [::bo])",
        "view(shape { age: Int; salary: Int? }, subjects(knowledge, [::bo]), denied: [::salary])",
    );
    put(dir, "main.ebo", &denied);
    failure(
        run(dir, &["start", "main.ebo", "answer", "job-3", "denied"]),
        "denied",
    );
    assert!(!dir.join("denied").exists());
}
#[test]
fn imported_observation_and_type_aliases_preserve_grants_and_checkpoint_dependencies() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let api = "pub receive = host::observe. pub Pixel = std::types::Float32. pub choose = std::prelude::if.";
    put(d, "prelude.ebo", api);
    put(
        d,
        "main.ebo",
        r#"
        ...project::prelude.
        selector = choose.
        ask = receive.
        image: Pixel[2] = ask("image").
        answer = selector(true,image[1],ask("other",Pixel)).
    "#,
    );
    let s = start(d);
    assert_eq!(s["pending"]["channel"], "image");
    assert_eq!(
        s["pending"]["contract"],
        json!({"dtype":"Float32","shape":[2]})
    );
    reply(d, &s, json!([3, 9]));
    failure(resume(d, "start", "out", "other"), "denied");
    let end = accept(d, "start", "out", "image");
    assert_eq!(end["result"], 9.0);
    assert_eq!(end["receipts"].as_array().unwrap().len(), 1);
    put(d, "prelude.ebo", &api.replace("Float32", "Float64"));
    failure(run(d, &["replay", "main.ebo", "out"]), "changed");
}
