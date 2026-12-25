use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn run(command: &str, text: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(command.split(' '))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn reports_unicode_columns_and_surviving_symbols() {
    let out = run("inspect symbols", "x = \"😀\" + .\nvalid = 2.");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .starts_with("-:1:11 [S001]")
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "-:2:1 valid\n");
}

#[test]
fn check_never_loads_dependencies() {
    let out = run("check", "people = import(\"./missing.ebo\").");
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
}

#[test]
fn reports_package_version() {
    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            concat!("ebo ", env!("CARGO_PKG_VERSION"), "\n")
        );
    }
}
