//! A stream is one granted request, even across more than 64 batches.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(dir: &Path, provider: &str, size: u32, options: &[&str]) -> Output {
    let program = dir.join("reader.ebo");
    fs::write(
        &program,
        r#"...std::prelude.
pub request(input) = (
    kind: input::kind,
    key: "data",
    text: "SELECT generate_series(1, $1::integer) AS id, NULL AS blank",
    params: ["256"],
    batchSize: input::size,
    state: 0
).
pub resume(state, reply) = reply::value.
"#,
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "io"])
        .arg(program)
        .arg(json!({"kind":provider,"size":size}).to_string())
        .args(options)
        .output()
        .unwrap()
}

fn results(out: Output) -> Vec<Value> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["result"].take())
        .collect()
}

#[test]
fn records_complete_csv_rows_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.csv");
    let log = dir.path().join("log");
    fs::write(
        &file,
        "id,note\r\n001,\"first\nsecond\"\r\n002,\r\n003,\"a,b\"\r\n004,end\r\n",
    )
    .unwrap();
    let live = results(run(
        dir.path(),
        "Csv",
        2,
        &[
            "--grant",
            "Csv",
            "data",
            file.to_str().unwrap(),
            "--record",
            log.to_str().unwrap(),
        ],
    ));
    assert_eq!(
        live,
        vec![
            json!({"columns":["id","note"],"rows":[["001","first\nsecond"],["002",""]],"done":false}),
            json!({"columns":["id","note"],"rows":[["003","a,b"],["004","end"]],"done":true})
        ]
    );
    fs::remove_file(file).unwrap();
    let replay = ["--replay", log.to_str().unwrap()];
    assert_eq!(results(run(dir.path(), "Csv", 2, &replay)), live);
    let data = fs::read_to_string(&log).unwrap();
    fs::write(&log, format!("{}\n", data.lines().next().unwrap())).unwrap();
    assert!(!run(dir.path(), "Csv", 2, &replay).status.success());
}

#[test]
fn empty_and_invalid_streams() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.csv");
    let grant = ["--grant", "Csv", "data", file.to_str().unwrap()];
    fs::write(&file, "id\n").unwrap();
    assert_eq!(
        results(run(dir.path(), "Csv", 1, &grant)),
        vec![json!({"columns":["id"],"rows":[],"done":true})]
    );
    for size in [0, 65537] {
        assert!(!run(dir.path(), "Csv", size, &grant).status.success());
    }
    assert!(!run(dir.path(), "Csv", 1, &[]).status.success());
    fs::write(&file, "id\n1\n2\n3,bad\n").unwrap();
    assert!(!run(dir.path(), "Csv", 1, &grant).status.success());
}

#[test]
fn state_crosses_many_batches() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.csv");
    fs::write(
        &file,
        format!(
            "id\n{}",
            "12345678901234567890123456789012\n".repeat(270000)
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args([
            "app",
            "io",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integration/csv/stream.ebo"
            ),
            r#""data""#,
            "--grant",
            "Csv",
            "data",
        ])
        .arg(file)
        .output()
        .unwrap();
    assert_eq!(
        results(output),
        vec![json!({"columns":["id"],"rows":270000,"batches":66})]
    );
}

#[test]
#[ignore = "set PGDATABASE to a local test database"]
fn postgres_cursor_preserves_order_and_nulls() {
    let dir = tempfile::tempdir().unwrap();
    let db = std::env::var("PGDATABASE").unwrap();
    let batches = results(run(
        dir.path(),
        "Postgres",
        3,
        &["--grant", "Postgres", "data", &db],
    ));
    assert_eq!(batches.len(), 86);
    let mut seen = 0;
    for (i, batch) in batches.iter().enumerate() {
        assert_eq!(batch["done"], i == 85);
        assert_eq!(batch["columns"], json!(["id", "blank"]));
        for row in batch["rows"].as_array().unwrap() {
            seen += 1;
            assert_eq!(row, &json!([seen.to_string(), null]));
        }
    }
    assert_eq!(seen, 256);
}

#[test]
fn stops_before_late_invalid_records_and_keeps_headerless_first_row() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("first.ebo");
    fs::write(
        &program,
        r#"...std::prelude.
pub request(key) = (kind: "Csv", key: key, header: false, batchSize: 1, state: 0).
pub resume(state, reply) = (tag: "Done", value: reply::value).
"#,
    )
    .unwrap();
    let file = dir.path().join("data.csv");
    fs::write(&file, "001,tea\n002,coffee\nmalformed\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["app", "io"])
        .arg(program)
        .args([r#""data""#, "--grant", "Csv", "data"])
        .arg(file)
        .output()
        .unwrap();
    assert_eq!(
        results(output),
        vec![
            json!({"tag":"Done","value":{"columns":["column1","column2"],"rows":[["001","tea"]],"done":false}})
        ]
    );
}
