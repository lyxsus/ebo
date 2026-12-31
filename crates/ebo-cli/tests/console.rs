use std::io::Write;
use std::process::{Command, Stdio};

fn console(options: &[&str]) -> std::process::Output {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("echo.ebo");
    std::fs::write(
        &file,
        r#"
...std::prelude.
pub console(q) = (action: "read", state: q::args[0]).
pub line(s, x) = if(x == "post",
    (action: "post", state: s, body: "{}"),
    (action: "read", text: std::text::format(s, x), state: s)).
pub response(s, raw) = (action: "exit", text: std::text::format(s, raw::status)).
"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "console"])
        .args(options)
        .arg(file)
        .arg("--help")
        .env_remove("EBO_AUTH_MISSING_TEST")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"one\r\ntwo\npost\n")
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn lines_keep_state_and_missing_key_returns_to_ebo() {
    let out = console(&["--post", "https://example.org/", "EBO_AUTH_MISSING_TEST"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"--helpone\n--helptwo\n--help0\n");
}

#[test]
fn no_implicit_post_or_openai_key_forwarding() {
    let denied = console(&[]);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires --post"));
    let wrong = console(&["--post", "https://example.org/", "OPENAI_API_KEY"]);
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("invalid console credential"));
}
