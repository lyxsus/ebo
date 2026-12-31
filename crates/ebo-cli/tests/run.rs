use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

const SOURCE: &str = include_str!("../../../examples/review.ebo");
const TTL: &str = include_str!("../../../examples/review.ttl");
const X: &str = "https://example.org/review/";

fn invoke(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn run(dir: &Path, source: &str) -> Output {
    fs::write(dir.join("case.ebo"), source).unwrap();
    invoke(dir, &["run", "--json", "case.ebo"])
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into()
}

fn diagnostic(output: &Output, code: &str, line: usize, column: usize) -> Value {
    let error: Value =
        serde_json::from_slice(&output.stderr).unwrap_or_else(|_| panic!("{}", stderr(output)));
    assert_eq!(error["code"], code, "{error}");
    assert_eq!(error["line"], line, "{error}");
    assert_eq!(error["column"], column, "{error}");
    assert!(
        Path::new(error["file"].as_str().unwrap()).ends_with("case.ebo"),
        "{error}"
    );
    error
}

fn document(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", stderr(output)))
}

#[test]
fn real_example_in_another_directory_with_a_decoy_graph() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("review.ttl"), "broken").unwrap();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/review.ebo");
    let human = invoke(dir.path(), &["run", path]);
    assert!(human.status.success(), "{}", stderr(&human));
    assert!(human.stderr.is_empty());
    let text = String::from_utf8(human.stdout).unwrap();
    for fragment in [
        "7 rows",
        "9 witnesses",
        "why(?r = ::bo, ?w = ::b1)",
        "2 witnesses",
        "?t = ::graphs",
        "?t = ::logic",
        "#10  bo: Fellow.",
        "#1  Fellow rdfs::subClassOf Researcher.",
    ] {
        assert!(text.contains(fragment), "{text}");
    }
    let machine = invoke(dir.path(), &["run", "--json", path]);
    assert!(machine.status.success(), "{}", stderr(&machine));
    assert!(machine.stderr.is_empty());
    let data = document(&machine);
    assert_eq!(data["columns"], json!(["?r", "?w"]));
    assert_eq!(data["keys"].as_array().unwrap().len(), 7);
    assert_eq!(
        data["selected"],
        json!([format!("{X}bo"), format!("{X}b1")])
    );
    assert_eq!(data["witnesses"].as_array().unwrap().len(), 2);
    for (i, topic) in ["graphs", "logic"].iter().enumerate() {
        let proof = &data["witnesses"][i];
        assert_eq!(proof["terms"]["?t"], format!("{X}{topic}"));
        assert_eq!(proof["paths"].as_array().unwrap().len(), 5);
        assert_eq!(proof["paths"][2][0][2], format!("{X}Fellow"));
        assert_eq!(proof["paths"][2][1][2], format!("{X}Researcher"));
    }
}

#[test]
fn no_support_is_a_completed_query_with_an_absent_selection() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("review.ttl"), TTL).unwrap();
    let output = run(dir.path(), &SOURCE.replace("subclass", "none"));
    assert!(output.status.success());
    let error = diagnostic(&output, "E003", 11, 1);
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("no matching row") && message.contains("bo"),
        "{error}"
    );
    let data = document(&output);
    assert_eq!(data["keys"].as_array().unwrap().len(), 5);
    assert_eq!(data["witnesses"], json!([]));
}

#[test]
fn unmet_output_promises_preserve_candidates_but_fail_checked_execution() {
    let dir = tempdir().unwrap();
    let graph = TTL.replace(":cy a :Researcher ;", ":cy");
    fs::write(dir.path().join("review.ttl"), graph).unwrap();
    let source = SOURCE
        .replace("pattern(?r,", "pattern(?r: Researcher,")
        .replace("?r: Researcher.", "");
    let output = run(dir.path(), &source);
    assert_eq!(output.status.code(), Some(1));
    diagnostic(&output, "E004", 4, 21);
    let data = document(&output);
    assert_eq!(data["keys"].as_array().unwrap().len(), 7);
    assert_eq!(
        data["unproven"],
        json!([{
            "key":[format!("{X}cy"), format!("{X}c1")],
            "variable":"?r", "class":format!("{X}Researcher")
        }])
    );
    let filtered = run(dir.path(), SOURCE);
    assert!(filtered.status.success());
    assert_eq!(document(&filtered)["keys"].as_array().unwrap().len(), 6);
}

#[test]
fn invalid_programs_fail_before_reading_and_bad_turtle_never_publishes_a_prefix() {
    let dir = tempdir().unwrap();
    for (source, code) in [
        (SOURCE.replace("ctx =", "ctx = . ctx ="), "S001"),
        (
            SOURCE.replace("rows =", "ignored = nope(ctx). rows ="),
            "M003",
        ),
        (SOURCE.replace("w: b1", "r: b1"), "R003"),
    ] {
        let output = run(dir.path(), &source);
        assert_eq!(output.status.code(), Some(1));
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["code"], code, "{error}");
        assert!(!stderr(&output).contains("E001"));
        assert!(output.stdout.is_empty());
    }
    let missing = run(dir.path(), SOURCE);
    assert_eq!(missing.status.code(), Some(2));
    diagnostic(&missing, "E001", 2, 21);
    assert!(stderr(&missing).contains("./review.ttl"));
    for command in ["check", "inspect tree", "inspect symbols"] {
        let args: Vec<_> = command.split(' ').chain(["case.ebo"]).collect();
        assert!(invoke(dir.path(), &args).status.success());
    }
    fs::write(dir.path().join("review.ttl"), format!("{TTL}<urn:bad>")).unwrap();
    let invalid = run(dir.path(), SOURCE);
    assert_eq!(invalid.status.code(), Some(1));
    diagnostic(&invalid, "E002", 2, 21);
    assert!(invalid.stdout.is_empty());
}

#[test]
fn load_is_scoped_to_the_source_directory() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().join("program");
    let sub = root.join("facts");
    fs::create_dir_all(&sub).unwrap();
    let outside = scratch.path().join("review.ttl");
    fs::write(&outside, TTL).unwrap();
    fs::write(sub.join("data.ttl"), TTL).unwrap();
    let allowed = run(&root, &SOURCE.replace("./review.ttl", "facts/data.ttl"));
    assert!(allowed.status.success(), "{}", stderr(&allowed));
    let denied = |resource: &str| {
        let result = run(&root, &SOURCE.replace("./review.ttl", resource));
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(
            stderr(&result).contains("inside the program directory"),
            "{}",
            stderr(&result)
        );
    };
    for resource in [
        "../review.ttl",
        "facts",
        "https://example.invalid/x",
        outside.to_str().unwrap(),
    ] {
        denied(resource);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside, root.join("escape.ttl")).unwrap();
        denied("./escape.ttl");
    }
    for args in [
        &["run", "-"][..],
        &["run", "--start", "dataset", "case.ebo"],
        &["check", "--jsn", "case.ebo"],
    ] {
        assert_eq!(invoke(&root, args).status.code(), Some(2));
    }
}

#[test]
fn a_local_subclass_property_is_distinct_from_the_standard_predicate() {
    let dir = tempdir().unwrap();
    let source = SOURCE.replace(
        "?r: Researcher.",
        "?r: Researcher. Fellow subClassOf Researcher.",
    );
    let graph = format!("{TTL}\n:Fellow :subClassOf :Researcher .");
    fs::write(dir.path().join("review.ttl"), graph).unwrap();
    fs::write(dir.path().join("query.ebo"), &source).unwrap();
    let output = invoke(dir.path(), &["run", "query.ebo"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Fellow subClassOf Researcher."));
    assert!(text.contains("Fellow rdfs::subClassOf Researcher."));
    let shadowed = format!("rdfs:: = <urn:custom:>.\n{source}");
    fs::write(dir.path().join("query.ebo"), shadowed).unwrap();
    let output = invoke(dir.path(), &["run", "query.ebo"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Fellow <http://www.w3.org/2000/01/rdf-schema#subClassOf> Researcher."));
}
