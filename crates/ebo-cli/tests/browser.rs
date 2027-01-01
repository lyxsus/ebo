//! Exercise the real IO boundary without requiring either browser to be installed.
#![cfg(unix)]
use ebo_runtime as _;
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn browser_preflight_and_replay() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("client.ebo");
    let log = temp.path().join("log");
    fs::write(
        &file,
        r#"
        pub request(plan) = (kind: "Browser", key: "demo", session: plan, state: 0).
        pub resume(stage, reply) = reply::value.
    "#,
    )
    .unwrap();
    let grant = "integration/browser/blood.json";
    let args = ["--grant", "Browser", "demo", grant];
    let run = |plan: &Value, options: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .env_remove("EBO_BLOOD")
            .args(["app", "io"])
            .arg(&file)
            .arg(plan.to_string())
            .args(options)
            .output()
            .unwrap();
        let error = String::from_utf8(out.stderr).unwrap();
        let output = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.success(), success, "{output}{error}");
        if success {
            output
        } else {
            format!("{output}{error}")
        }
    };
    let mut plan = json!({
        "engine":"blood", "timeoutMs":5000, "viewport":{"width":400,"height":320},
        "pages":[{"url":"https://demo.invalid/card","actions":[{"op":"text","selector":"h1"}]}]
    });
    assert!(run(&plan, &[], false).contains("resource grant mismatch"));
    let log_path = log.to_str().unwrap();
    let record = [&args[..], &["--record", log_path]].concat();
    let live = run(&plan, &record, true);
    assert_eq!(
        serde_json::from_str::<Value>(&live).unwrap()["result"]["error"],
        "Unavailable"
    );
    let replay = ["--replay", log_path];
    assert_eq!(run(&plan, &replay, true), live);
    let original = fs::read_to_string(&log).unwrap();
    let mut forged: Value = serde_json::from_str(&original).unwrap();
    forged["value"]["engine"] = json!("chromium");
    forged["digest"] = json!(ebo_modules::content_id(
        forged["value"].to_string().as_bytes()
    ));
    fs::write(&log, format!("{forged}\n")).unwrap();
    assert!(run(&plan, &replay, false).contains("browser engine mismatch"));
    fs::write(&log, original).unwrap();
    plan["pages"][0]["url"] = json!("https://demo.invalid/other");
    assert!(run(&plan, &replay, false).contains("receipt mismatch"));
    assert!(run(&plan, &args, false).contains("URL not granted"));
    plan["pages"][0]["url"] = json!("https://demo.invalid/card");
    for (action, error) in [
        (json!({"op":"eval","code":"1"}), "Unsupported"),
        (json!({"op":"text","selector":42}), "Malformed"),
        (json!({"op":"screenshot","path":"out.png"}), "Malformed"),
        (
            json!({"op":"wait","selector":"body","timeoutMs":0}),
            "Malformed",
        ),
    ] {
        plan["pages"][0]["actions"][0] = action;
        let row: Value = serde_json::from_str(&run(&plan, &args, true)).unwrap();
        assert_eq!(row["result"]["error"], error);
        assert_eq!(row["result"]["at"], json!([0, 0]));
    }
    plan["viewport"]["width"] = json!(2049);
    assert!(run(&plan, &args, false).contains("browser session limit"));
    plan["engine"] = json!("chromium");
    assert!(run(&plan, &args, false).contains("browser engine mismatch"));
}
