//! Exercise the Csv grant through the same CLI used by the example.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn program() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../integration/csv/read.ebo"
    ))
}

fn csv(file: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ebo"));
    command
        .args(["app", "io"])
        .arg(program())
        .args([r#""input""#, "--grant", "Csv", "input"])
        .arg(file);
    command
}

fn result(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"].take()
}

#[test]
fn preserves_csv_fields_and_replays_without_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.csv");
    let log = dir.path().join("receipt.jsonl");
    fs::write(
        &file,
        "\u{feff}id,note,note\r\n001,\"tea, \"\"hot\"\"\",\r\n002,\"two\nlines\",東京\r\n",
    )
    .unwrap();
    let live = result(csv(&file).arg("--record").arg(&log).output().unwrap());
    assert_eq!(
        live,
        json!({"columns":["id","note","note"],"rows":[["001","tea, \"hot\"",""],["002","two\nlines","東京"]]})
    );
    fs::remove_file(&file).unwrap();
    let replay = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "io"])
        .arg(program())
        .args([r#""input""#, "--replay"])
        .arg(log)
        .output()
        .unwrap();
    assert_eq!(result(replay), live);
}

#[test]
fn empty_and_header_only_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.csv");
    for (input, columns) in [("", json!([])), ("a,b\n", json!(["a", "b"]))] {
        fs::write(&file, input).unwrap();
        assert_eq!(
            result(csv(&file).output().unwrap()),
            json!({"columns":columns,"rows":[]})
        );
    }
}

#[test]
fn refuses_bad_input_or_wrong_grant() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.csv");
    for input in [b"a,b\n1\n".as_slice(), b"id\n\xff"] {
        fs::write(&file, input).unwrap();
        let out = csv(&file).output().unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
    fs::write(&file, "a\n1\n").unwrap();
    let wrong = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "io"])
        .arg(program())
        .args([r#""input""#, "--grant", "Read", "input"])
        .arg(file)
        .output()
        .unwrap();
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("grant mismatch"));
}

#[test]
fn headerless_keeps_the_first_record() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.csv");
    let reader = dir.path().join("reader.ebo");
    fs::write(&file, "001,tea\n002,coffee\n").unwrap();
    fs::write(
        &reader,
        r#"...std::prelude.
pub request(flag) = (kind: "Csv", key: "data", header: flag, state: "read").
pub resume(stage, reply) = reply::value.
"#,
    )
    .unwrap();
    let read = |flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["app", "io"])
            .arg(&reader)
            .args([flag, "--grant", "Csv", "data"])
            .arg(&file)
            .output()
            .unwrap()
    };
    assert_eq!(
        result(read("false")),
        json!({"columns":["column1","column2"],"rows":[["001","tea"],["002","coffee"]]})
    );
    assert!(!read("1").status.success());
}
