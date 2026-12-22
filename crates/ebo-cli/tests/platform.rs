use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), ok, "{log}");
    log
}
#[test]
fn directory() {
    assert!(run(&["test", "integration/platform/m43.ebo"], true).contains("4/4"));
    for (expr, msg) in [
        (
            r#"indexByKey([(k: 1, v: 1),(k: 1, v: 2)], "k")"#,
            "duplicate key",
        ),
        (
            "applyDelta(graph { a b c. },graphDelta(graph {},graph {}))",
            "stale graph base",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let f = temp.path().join("reject.ebo");
        std::fs::write(
            &f,
            format!("...std::prelude. ...std::collections. :: = <urn:t:>. result = {expr}."),
        )
        .unwrap();
        let log = run(&["run", f.to_str().unwrap()], false);
        assert!(log.contains(msg), "{log}");
    }
}

#[test]
fn inference() {
    let file = "integration/platform/m44.ebo";
    assert!(run(&["test", file], true).contains("5/5"));
    let log = run(&["apply", file, "choose", r#"[1,"no",true]"#], false);
    assert!(log.contains("Int"), "{log}");
}

#[test]
fn materialization() {
    assert!(run(&["test", "integration/platform/m45.ebo"], true).contains("5/5"));
}
