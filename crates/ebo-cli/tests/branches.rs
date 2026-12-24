use std::{path::Path, process::Command};
#[test]
fn forks_match_independent_attention_and_recurrence() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration/investigation");
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["model", "branch", "branch.ebo", "tree.json"])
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
#[test]
fn rectangular_suffix_and_explicit_budget() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration/investigation");
    let cli = || Command::new(env!("CARGO_BIN_EXE_ebo"));
    let output = cli()
        .current_dir(dir)
        .args(["run", "--json", "--select", "answer", "window.ebo"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["values"]["answer"], serde_json::json!([[[2.], [2.5]]]));
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("big.ebo");
    std::fs::write(
        &path,
        "x=repeatAxis(Float32[2],1048577,0). answer=mean(square(x)).",
    )
    .unwrap();
    for (args, ok) in [
        (vec![], true),
        (vec!["--tensor-cells", "1048576"], false),
        (vec!["--memory-limit", "16M"], false),
    ] {
        let r = cli()
            .args(args)
            .args(["run", "--select", "answer"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            r.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&r.stderr)
        );
    }
}
