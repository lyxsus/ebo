use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .unwrap();
    assert_eq!(o.status.success(), ok, "{:?}", o);
    String::from_utf8(o.stdout).unwrap()
}
#[test]
fn atomic_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    let file = path.to_str().unwrap();
    let data = "integration/platform/m49.ebo";
    run(&["db", "commit", file, "0", data], true);
    for (a, t) in [
        ("s", "<urn:library:ada>"),
        ("p", "<urn:library:borrows>"),
        ("o", "<urn:library:paper>"),
        ("g", "<urn:library:provenance>"),
    ] {
        assert!(run(&["db", "find", file, a, t], true).contains("urn:library:paper"));
    }
    run(&["db", "commit", file, "0", data], false);
    run(
        &["db", "commit", file, "1", "integration/platform/m44.ebo"],
        false,
    );
    assert!(run(&["db", "commit", file, "1", data], true).contains("\"added\":0"));
    run(&["db", "commit", file, "2", "examples/data.ebo"], true);
    assert_eq!(
        run(&["db", "show", file, "1"], true),
        include_str!("../../../integration/platform/m49.ebo")
    );
    assert!(run(&["db", "find", file, "s", "<urn:library:ada>"], true).is_empty());
}
