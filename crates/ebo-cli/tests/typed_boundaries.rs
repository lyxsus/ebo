mod common;

use common::{failure, invoke, success};
use std::path::Path;

#[test]
fn exported_contracts_preserve_boundary_behavior() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let suite = root.join("integration/typed-boundaries/tests.ebo");
    let output = invoke(&root, &suite, &["test"]);
    let report = success(output);
    let passed = report
        .lines()
        .filter(|line| line.starts_with("ok test_"))
        .count();
    assert_eq!(passed, 8, "{report}");
}

#[test]
fn duplicate_key_fails_during_json_parsing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = root.join("integration/typed-boundaries/duplicate.ebo");
    let output = invoke(&root, &fixture, &["run", "--offline", "--select", "reply"]);
    let error = failure(output, r#"JSON object repeats the key "id""#);
    assert!(error.contains("duplicate.ebo:2:9 [K001]"), "{error}");
}
