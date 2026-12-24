//! What Ebo prints for people, and the commands that treat both kinds of
//! saved data alike.
#[allow(dead_code)]
mod common;
use common::{failure, invoke, put, success};
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn ebo(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn values_print_in_ebo_notation() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let source = r#"...std::prelude. ...std::rdf::prelude. ...std::relations::{transitive}.
        ...std::nn::prelude. ...std::logic.
        :: = <urn:x:>.
        parentEdge = edge(::parent).
        ancestor = transitive(parentEdge).
        grid = Float64[[1, 2], [3, 4]].
        name = "Ada \"A\" Lovelace".
        third = 1/3.
        pair = (left: ::ada, right: [true, 2])."#;
    let file = put(d, "values.ebo", source);
    let text = success(invoke(d, &file, &["run"]));
    for line in [
        "parentEdge = edge(::parent)",
        "ancestor = transitive(edge(::parent))",
        "grid = Float64[[1.0, 2.0], [3.0, 4.0]]",
        r#"name = "Ada \"A\" Lovelace""#,
        "third = 1/3",
        "pair = (left: ::ada, right: [true, 2])",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    // Programs still read plain JSON.
    let json: Value = serde_json::from_str(&success(invoke(d, &file, &["run", "--json"]))).unwrap();
    assert_eq!(json["values"]["name"], "Ada \"A\" Lovelace");
}

#[test]
fn check_reports_names_types_and_style_together() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let good = put(d, "good.ebo", "answer = 42.");
    let text = success(invoke(d, &good, &["check"]));
    assert!(text.contains("no problems found"), "{text}");
    let bad = put(d, "bad.ebo", "pub f(x: Integer) = x.\nz = missing(1).");
    let out = invoke(d, &bad, &["check"]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8(out.stderr).unwrap();
    assert!(
        text.contains("Integer") && text.contains("missing"),
        "{text}"
    );
    success(invoke(d, &bad, &["check", "--syntax"]));
}

#[test]
fn db_reads_a_journal_directory_and_a_database_file() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    put(d, "old.ebo", "<urn:x:bo> <urn:x:at> <urn:x:west>.");
    put(d, "new.ebo", "<urn:x:bo> <urn:x:at> <urn:x:east>.");
    success(ebo(
        d,
        &["db", "commit", "--journal", "history", "0", "old.ebo"],
    ));
    success(ebo(d, &["db", "commit", "facts.db", "0", "old.ebo"]));
    for (path, key) in [("history", "id"), ("facts.db", "revision")] {
        let head: Value = serde_json::from_str(&success(ebo(d, &["db", "head", path]))).unwrap();
        let base = match &head[key] {
            Value::String(id) => id.clone(),
            number => number.to_string(),
        };
        success(ebo(d, &["db", "patch", path, &base, "old.ebo", "new.ebo"]));
        let text = success(ebo(d, &["db", "show", path]));
        assert!(text.contains("urn:x:east") && !text.contains("urn:x:west"));
        let first = success(ebo(d, &["db", "show", path, &base]));
        assert!(first.contains("urn:x:west"), "{first}");
    }
}

#[test]
fn a_mistake_gets_a_short_answer() {
    let dir = tempfile::tempdir().unwrap();
    for (args, hint) in [
        (&["store", "head", "x"][..], "ebo db"),
        (&["session", "start"], "ebo app session"),
        (&["run", "--jsn", "a.ebo"], "--json"),
    ] {
        let out = ebo(dir.path(), args);
        assert_eq!(out.status.code(), Some(2));
        let text = failure(out, "Did you mean");
        assert!(text.contains(hint) && text.lines().count() < 6, "{text}");
    }
    let help = success(ebo(dir.path(), &["run", "--help"]));
    assert!(help.contains("Usage: ebo run"), "{help}");
}

#[test]
fn long_lists_are_cut_unless_full() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let list = |n: u32| (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
    let source = format!("long = [{}].\nnest = [[{}]].\n", list(250), list(101));
    let file = put(d, "long.ebo", &source);
    let text = success(invoke(d, &file, &["run"]));
    assert!(text.contains("… 150 more") && text.contains("… 1 more"), "{text}");
    assert!(!text.contains("249"), "{text}");
    let full = success(invoke(d, &file, &["run", "--full"]));
    assert!(full.contains("249") && !full.contains("more"), "{full}");
    let json: Value = serde_json::from_str(&success(invoke(d, &file, &["run", "--json"]))).unwrap();
    assert_eq!(json["values"]["long"].as_array().unwrap().len(), 250);
}

#[test]
fn a_source_file_may_hold_more_than_a_million_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let source = format!("long = [{}].\n", vec!["0"; 360_000].join(", "));
    let file = put(d, "big.ebo", &source);
    let text = success(invoke(d, &file, &["run"]));
    assert!(text.contains("… 359900 more"));
}
