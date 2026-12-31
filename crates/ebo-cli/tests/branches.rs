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
    // Exceed each limit by one cell, independent of temporary allocations.
    for (cells, args, ok) in [
        (1_048_577, vec![], true),
        (1_048_577, vec!["--tensor-cells", "1048576"], false),
        (4_194_305, vec![], true),
        (4_194_305, vec!["--memory-limit", "16M"], false),
    ] {
        std::fs::write(
            &path,
            format!("x=repeatAxis(Float32[2],{cells},0). answer=mean(square(x))."),
        )
        .unwrap();
        let r = cli()
            .args(&args)
            .args(["run", "--select", "answer"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            r.status.success(),
            ok,
            "{cells} cells with {args:?}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        if !ok {
            let error = String::from_utf8_lossy(&r.stderr);
            assert!(
                error.contains("oversized axis repeat") || error.contains("M009"),
                "{error}"
            );
        }
    }
}

#[test]
fn branch_dispatch_cap_and_fast_math_fallback() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integration/investigation");
    let run = |backend: &str, fast: bool, cap: Option<&str>| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ebo"));
        c.current_dir(&dir)
            .env("EBO_KV_BACKEND", backend)
            .env("EBO_KV_STATS", "1")
            .env_remove("EBO_KV_BYTES");
        if let Some(n) = cap {
            c.env("EBO_KV_BYTES", n);
        }
        if fast {
            c.arg("--fast-math");
        }
        c.args(["model", "branch", "branch.ebo", "tree.json"])
            .output()
            .unwrap()
    };
    let r = run("contiguous", false, None);
    assert!(r.status.success());
    let paged = run("paged", false, None);
    assert!(
        paged.status.success(),
        "{}",
        String::from_utf8_lossy(&paged.stderr)
    );
    assert_eq!(paged.stdout, r.stdout);
    let stats = String::from_utf8(paged.stderr).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(stats.trim().strip_prefix("ebo_kv ").unwrap()).unwrap();
    assert_eq!(v["backend"], "paged");
    assert_eq!(v["layers"], 5);
    assert_eq!(v["copiedBytes"], 16);
    assert_eq!(v["liveBytes"], 0);
    let auto = run("auto", false, None);
    assert!(auto.status.success());
    assert_eq!(auto.stdout, r.stdout);
    assert_eq!(auto.stderr, r.stderr);
    assert_eq!(run("auto", false, Some("512")).stderr, stats.as_bytes());
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    if is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx2") {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tree.json");
        for (n, backend) in [(127, "contiguous"), (128, "paged")] {
            let input = serde_json::json!([{"tokens":vec![0;n-2]},{"parent":0,"tokens":[1]},{"parent":0,"tokens":[2]}]);
            std::fs::write(&path, input.to_string()).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
                .current_dir(&dir)
                .env_remove("EBO_KV_BACKEND")
                .env_remove("EBO_KV_BYTES")
                .env("EBO_KV_STATS", "1")
                .args(["model", "branch", "branch.ebo"])
                .arg(&path)
                .output()
                .unwrap();
            let message = String::from_utf8(out.stderr).unwrap();
            assert!(out.status.success(), "{message}");
            let stats: serde_json::Value =
                serde_json::from_str(message.trim().strip_prefix("ebo_kv ").unwrap()).unwrap();
            assert_eq!(stats["backend"], backend);
            if n == 128 {
                assert_eq!(stats["layers"], 3);
            }
        }
    }
    let refused = run("paged", false, Some("511"));
    assert!(!refused.status.success() && refused.stdout.is_empty());
    let msg = String::from_utf8_lossy(&refused.stderr);
    assert!(
        msg.contains("KV page budget exhausted") && msg.contains("\"liveBytes\":0"),
        "{msg}"
    );
    let fast = run("auto", true, None);
    assert!(fast.status.success());
    assert!(String::from_utf8_lossy(&fast.stderr).contains("contiguous"));
    assert!(!run("paged", true, None).status.success());
}
