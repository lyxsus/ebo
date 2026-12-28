//! CLI/editor acceptance coverage for inline conditional syntax.
//! Keep ignored until G1-G5 pass in the runtime acceptance suite.
use serde_json::Value;
use std::{fs, process::Command};
use tempfile::tempdir;

fn invoke(args: &[&str], file: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .arg(file)
        .output()
        .unwrap()
}

#[test]
#[ignore = "G6: run after parser/editor integration and G1-G5 pass"]
fn g6_cli_check_format_and_error_recovery_keep_following_fields() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("conditional.ebo");
    let valid = "ready = true. left = 1. right = 2. result = if ready then left else right.\n";
    fs::write(&file, valid).unwrap();

    let check = invoke(&["check", "--json"], &file);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let formatted = invoke(&["fmt"], &file);
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    let text = String::from_utf8_lossy(&formatted.stdout);
    assert!(text.contains("if ready then left else right"), "{text}");
    fs::write(&file, text.as_ref()).unwrap();
    let formatted_again = invoke(&["fmt"], &file);
    assert!(formatted_again.status.success());
    assert_eq!(String::from_utf8_lossy(&formatted_again.stdout), text);

    fs::write(&file, "record = { bad: if ready then ; kept: 7 }.\n").unwrap();
    let broken = invoke(&["check", "--json"], &file);
    assert!(!broken.status.success());
    let diagnostics: Vec<Value> = format!(
        "{}\n{}",
        String::from_utf8_lossy(&broken.stdout),
        String::from_utf8_lossy(&broken.stderr)
    )
    .lines()
    .filter_map(|line| serde_json::from_str(line).ok())
    .collect();
    assert!(!diagnostics.is_empty());
    let tree = invoke(&["tree"], &file);
    assert!(!tree.status.success());
    let recovered = String::from_utf8_lossy(&tree.stdout);
    assert!(
        recovered.contains("kind: Field") && recovered.contains("kept"),
        "parser/editor recovery lost the following field node: {recovered}"
    );
}
