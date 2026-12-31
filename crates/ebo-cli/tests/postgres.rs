//! The live tests use only expressions and generated rows.
use serde_json::{Value, json};
use std::process::{Command, Output};

fn call(sql: &str, params: Value, database: Option<&str>) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("query.ebo");
    std::fs::write(&file, r#"...std::prelude.
pub request(input) = (kind: "Postgres", key: "db", text: input::sql, params: input::params, state: "query").
pub resume(stage, reply) = reply::value.
"#).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ebo"));
    cmd.args(["app", "io"])
        .arg(file)
        .arg(json!({"sql":sql, "params":params}).to_string());
    if let Some(db) = database {
        cmd.args(["--grant", "Postgres", "db", db]);
    }
    cmd.output().unwrap()
}

fn result(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].take()
}

#[test]
fn requires_grant() {
    let out = call("SELECT 1", json!([]), None);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("grant mismatch"));
}

#[test]
#[ignore = "set PGDATABASE to a local test database"]
fn reads_postgres() {
    let name = std::env::var("PGDATABASE").unwrap();
    let db = Some(name.as_str());
    let literal = "Ada's $1; SELECT 2";
    let data = result(call(
        "SELECT $1 AS a, $2 AS b, current_setting('transaction_read_only') AS ro, 9007199254740993 AS big",
        json!([literal, null]),
        db,
    ));
    assert_eq!(
        data,
        json!({"columns":["a","b","ro","big"],"rows":[[literal,null,"on","9007199254740993"]]})
    );
    assert_eq!(
        result(call("SELECT 1 AS n WHERE false", json!([]), db)),
        json!({"columns":["n"],"rows":[]})
    );
    let many = result(call("SELECT generate_series(1,257)", json!([]), db));
    assert_eq!(many["rows"][256][0], "257");
    for sql in [
        "SELECT 1; SELECT 2",
        "SELECT $1::text",
        "SELECT generate_series(1,10001)",
    ] {
        assert!(!call(sql, json!([]), db).status.success(), "{sql}");
    }
}
