use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

const SOURCE: &str = include_str!("../../../examples/review.rdfx");
const DATA: &str = include_str!("../../../examples/review.ttl");

fn verify(root: &Path, bytes: &[u8]) -> Output {
    let mut run = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .current_dir(root)
        .args(["proof", "verify", "case.rdfx", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    run.stdin.take().unwrap().write_all(bytes).unwrap();
    run.wait_with_output().unwrap()
}
#[test]
fn independent_process_reloads_local_authority_and_checks_each_binding() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("case.rdfx"), SOURCE).unwrap();
    fs::write(root.join("review.ttl"), DATA).unwrap();
    let issue = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .current_dir(root)
        .args(["proof", "issue", "case.rdfx"])
        .output()
        .unwrap();
    assert!(issue.status.success(), "{:?}", issue.stderr);
    let ok = verify(root, &issue.stdout);
    assert!(ok.status.success());
    let receipt: Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(receipt["bindings"].as_array().unwrap().len(), 2);
    assert_eq!(receipt["steps"], 18);
    let original: Value = serde_json::from_slice(&issue.stdout).unwrap();
    let invalid = |p: Value| {
        let result = verify(root, &serde_json::to_vec(&p).unwrap());
        assert!(!result.status.success(), "{p}");
        assert!(result.stdout.is_empty());
    };
    for (pointer, replacement) in [
        ("/format", json!("rdfx-proof/2")),
        ("/proofs", json!([])),
        ("/proofs/0", original["proofs"][1].clone()),
        ("/proofs/0/1", original["proofs"][1][1].clone()),
        ("/proofs/0/0/assume", json!(9999)),
        ("/proofs/0/4/apply/inputs", json!([4, 3])),
        ("/proofs/0/7/apply/rule", json!(3)),
        ("/proofs/0/7/apply/inputs", json!([0, 1, 4, 5])),
    ] {
        let mut corrupt = original.clone();
        *corrupt.pointer_mut(pointer).unwrap() = replacement;
        invalid(corrupt);
    }
    for extra in ["facts", "rules", "profile", "goal", "authority"] {
        let mut corrupt = original.clone();
        corrupt[extra] = json!("producer");
        invalid(corrupt);
    }
    let mut single = original.clone();
    single["proofs"].as_array_mut().unwrap().pop();
    // A positive certificate never claims to enumerate all witnesses.
    assert!(
        verify(root, &serde_json::to_vec(&single).unwrap())
            .status
            .success()
    );
    fs::write(
        root.join("review.ttl"),
        DATA.replace(":graphs, :logic .", ":graphs ."),
    )
    .unwrap();
    invalid(original.clone());
    fs::write(root.join("review.ttl"), DATA).unwrap();
    for edit in [
        SOURCE.replace("subclass", "none"),
        SOURCE.replace("w: b1", "w: b2"),
    ] {
        fs::write(root.join("case.rdfx"), &edit).unwrap();
        invalid(original.clone());
        // Even rebinding the digest cannot change the permitted rules or query.
        let mut changed = original.clone();
        changed["source"] = json!(rdfx_modules::content_id(edit.as_bytes()));
        invalid(changed);
    }
}
