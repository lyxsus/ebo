use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn bundled_policy_is_independent_of_the_working_directory() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("types.rdfx"), "invalid decoy").unwrap();
    for (src, code) in [
        ("x=7. x*3==21.", 0),
        ("y=true+1. y.", 1),
        ("y=y. y.", 1),
        ("bad().", 2),
    ] {
        fs::write(tmp.path().join("main.rdfx"), src).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_rdfx"))
            .args(["typecheck", "--self-hosted", "--json", "main.rdfx"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{src} {out:?}");
        if code == 2 {
            assert!(out.stdout.is_empty());
            continue;
        }
        let j: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(j["ok"], code == 0);
        assert_eq!(j["profile"], "rdfx-types/1");
        assert_eq!(j["source"], rdfx_modules::content_id(src.as_bytes()));
        if code == 0 {
            assert_eq!(j["result"], "Bool");
        }
    }
}

#[test]
fn self_hosted_example_replays_with_native_inference_disabled() {
    let out = Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .args([
            "run",
            "--checked",
            "--json",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../examples/logic/selfhost.rdfx"
            ),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let j: Value = serde_json::from_slice(&out.stdout).unwrap();
    let v = &j["values"];
    assert_eq!(v["source"]["infer"], "none");
    assert_eq!(v["checked"], true);
    assert_eq!(v["verified"], true);
    assert_eq!(v["error"]["status"], "proved");
    assert_eq!(v["missing"]["status"], "unknown");
}
