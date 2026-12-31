use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn scope(body: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "scope"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn native_command_runs_without_a_lab_host() {
    let request = json!({
        "app":"...std::prelude. pub times(x) = x * 7.",
        "context":{"session":{"current":6}},
        "cells":[{"source":"app::times(ctx::session::current)"}]
    });
    let r = scope(&request.to_string());
    assert_eq!(r["value"], 42, "{r}");
    assert_eq!(r["calls"]["times"], 1);
    assert_eq!(r["control"], "finish");
}

#[test]
fn malformed_or_effectful_packets_have_no_result() {
    for body in ["[]", "{", r#"{"cells":[{"source":"observe(\"input\")"}]}"#] {
        let r = scope(body);
        assert!(r["error"].is_string(), "{r}");
        assert!(r.get("value").is_none());
    }
}

#[test]
fn resident_host_supplies_a_linked_module_and_only_selected_session_values() {
    use std::io::{BufRead, BufReader};
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "app",
            "session",
            "serve",
            "--offline",
            "integration/scoped/session.ebo",
            "main",
            "--capacity",
            "1",
            "--device",
            "cpu",
            "--permit",
            "request",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(
        input,
        "{}",
        json!({"session":"scoped-example","op":"start"})
    )
    .unwrap();
    let first: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    assert_eq!(first["state"], "pending", "{first}");
    let packet =
        json!({"order":{"quantity":3,"price":7},"source":"app::total(ctx::session::current) * 2"});
    writeln!(input, "{}", json!({"session":"scoped-example","op":"reply","id":first["pending"]["id"],"channel":"request","value":packet.to_string()})).unwrap();
    drop(input);
    let last: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(last["state"], "done", "{last}");
    assert_eq!(last["result"], 42);
}
