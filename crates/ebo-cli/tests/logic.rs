use serde_json::{Value, json};
use std::process::Command;

const SOURCE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/logic/rules.ebo"
);
fn invoke(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn source_rules_agree_with_native_review_and_reflect_their_proofs() {
    let declarations = invoke(&["typecheck", "--json", SOURCE]);
    assert_eq!(declarations["ok"], true);
    let run = invoke(&["run", "--checked", "--json", SOURCE]);
    let review = invoke(&[
        "run",
        "--json",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/review.ebo"),
    ]);
    let v = &run["values"];
    assert_eq!(v["answers"]["keys"], review["keys"]);
    assert_eq!(v["checked"], true);
    assert_eq!(v["roots"]["witness_count"], 2);
    assert_eq!(v["heads"]["witness_count"], 2);
    assert_eq!(v["support"]["status"], "proved");
    assert_eq!(
        v["support"]["nodes"].as_array().unwrap().last().unwrap()["supports"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        v["inherit"]["head"],
        json!([
            "?x",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            "?b"
        ])
    );
    assert!(
        v["support"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["origins"][0]["events"] == json!([1]))
    );
    assert_eq!(v["run"]["rounds"], 2);
}

#[test]
fn save_writes_a_new_file_that_the_same_rules_can_read() {
    let dir = tempfile::tempdir().unwrap();
    let save = |name: &str, file: &str| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["save", SOURCE, name])
            .arg(dir.path().join(file))
            .output()
            .unwrap()
    };
    let out = save("run", "run.trig");
    let note = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success() && note.contains("conclusions 8"),
        "{note}"
    );
    let text = std::fs::read_to_string(dir.path().join("run.trig")).unwrap();
    for (name, file, part) in [
        ("run", "run.trig", "already exists"),
        ("run", "run.ttl", ".trig"),
        ("goal", "goal.trig", "expected a derivation"),
    ] {
        let out = save(name, file);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(part));
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("run.trig")).unwrap(),
        text
    );

    let source = std::fs::read_to_string(SOURCE).unwrap();
    let program = dir.path().join("again.ebo");
    std::fs::write(&program, source.replace("../review.ttl", "./run.trig")).unwrap();
    let path = program.to_str().unwrap();
    let again = invoke(&["run", "--checked", "--json", path]);
    let first = invoke(&["run", "--checked", "--json", SOURCE]);
    assert_eq!(again["values"]["checked"], true);
    assert_eq!(again["values"]["answers"], first["values"]["answers"]);
}
