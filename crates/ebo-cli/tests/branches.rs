use std::{path::Path, process::Command};
#[test]
fn forks_match_independent_attention_and_recurrence() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration/investigation");
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["branch", "branch.ebo", "tree.json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for i in 1..=2 {
        assert_eq!(v[i]["answer"], v[i + 2]["answer"]);
        assert_eq!(v[i]["reusedTokens"], 2);
    }
    assert_eq!(v[1]["answer"], serde_json::json!([11, 2.0]));
    assert_eq!(v[2]["answer"], serde_json::json!([14, 3.0]));
}
