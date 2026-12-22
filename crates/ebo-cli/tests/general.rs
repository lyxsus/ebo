use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(if ok { out.stdout } else { out.stderr })
        .unwrap()
        .trim()
        .into()
}
#[test]
fn tagged() {
    let p = "integration/general/arithmetic.ebo";
    assert_eq!(run(&["apply", p, "double", "[21]"], true), "42");
    let mut a = [
        "apply",
        p,
        "factorial",
        r#"[{"n":5,"acc":1}]"#,
        "--steps",
        "6",
    ];
    assert_eq!(run(&a, true), "120");
    a[5] = "5";
    assert!(run(&a, false).contains("exhausted"));
}
#[test]
fn ledger() {
    let p = "integration/general/ledger.ebo";
    let a = "@integration/general/orders.json";
    assert_eq!(run(&["apply", p, "balance", a], true), "475");
    assert_eq!(run(&["apply", p, "alerts", a], true), r#"["Bo"]"#);
    assert_eq!(run(&["apply", p, "balance", "[[]]"], true), "0");
    run(&["apply", p, "balance", "[null]"], false);
}
#[test]
fn ordered_stream() {
    for n in ["1", "3"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integration/general"
            ))
            .args([
                "stream",
                "events.ebo",
                "price",
                n,
                "--replies",
                "rates.json",
            ])
            .stdin(
                std::fs::File::open(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../integration/general/events.jsonl"
                ))
                .unwrap(),
            )
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"250\n225\n375\n");
    }
}
#[test]
fn register_profile() {
    let p = "integration/general/cost.ebo";
    let out = run(&["profile", p, "quote", "[[3,2],[10,4]]"], true);
    let j: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(j["values"], serde_json::json!([36, 240]));
    assert_eq!(j["backend"], "register");
    assert_eq!(j["folded"], 1);
    assert!(j["shared"].as_u64().unwrap() > 0);
    assert!(run(&["profile", p, "clamp", "[[-1]]"], true).contains("reference"));
    run(&["profile", p, "quote", "[[9223372036854775807,2]]"], false);
}
#[test]
fn inventory() {
    let dir = tempfile::tempdir().unwrap();
    let base = [
        "state",
        "integration/general/inventory.ebo",
        dir.path().to_str().unwrap(),
    ];
    let submit = |s: &str, ok| run(&[base[0], base[1], base[2], s], ok);
    let a = r#"{"id":"a","base":0,"event":3}"#;
    let first = submit(a, true);
    assert!(first.contains("\"available\":7"));
    submit(r#"{"id":"b","base":0,"event":2}"#, false);
    submit(r#"{"id":"a","base":1,"event":2}"#, false);
    submit(r#"{"id":"b","base":1,"event":8}"#, false);
    assert_eq!(run(&base, true), first);
    assert!(submit(r#"{"id":"b","base":1,"event":5}"#, true).contains("\"reorder\":true"));
    assert_eq!(submit(a, true), first);
}
