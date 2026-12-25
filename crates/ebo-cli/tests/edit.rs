//! `ebo edit` changes one definition and leaves the rest as it was.
use serde_json::Value;
use std::{path::Path, process::Command};

fn ebo(file: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .arg("edit")
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    let text = if out.status.success() {
        out.stdout
    } else {
        out.stderr
    };
    (out.status.success(), String::from_utf8(text).unwrap())
}

fn problems(reply: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(reply).unwrap()["problems"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn each_operation_changes_only_its_definition() {
    let file = std::env::temp_dir().join(format!("ebo-edit-{}.ebo", std::process::id()));
    let read = || std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        "...std::prelude.\n\n# How many.\ntotal = 3.\nreport = {\n  half = total / 2.\n  half\n}.\n\
         main = report + total.\n",
    )
    .unwrap();

    let (_, listed) = ebo(&file, &["list"]);
    let ids: Vec<_> = serde_json::from_str::<Vec<Value>>(&listed)
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["total", "report", "report::half", "main"]);

    // Renaming follows the name's uses, and the ids of the others stay.
    let (ok, reply) = ebo(&file, &["rename", "total", "size"]);
    assert!(ok && problems(&reply).is_empty(), "{reply}");
    assert!(read().contains("size = 3.") && read().contains("half = size / 2."));
    assert!(read().contains("main = report + size."));

    let (ok, reply) = ebo(&file, &["replace", "report::half", "half = size * 2"]);
    assert!(ok && problems(&reply).is_empty(), "{reply}");
    assert!(
        read().contains("  half = size * 2.\n  half\n"),
        "{}",
        read()
    );

    let (ok, _) = ebo(
        &file,
        &["insert", "more = size + 1", "--after", "report::half"],
    );
    assert!(
        ok && read().contains("size * 2.\n  more = size + 1.\n"),
        "{}",
        read()
    );

    // The comment goes with its definition, and what used it is reported.
    let (ok, reply) = ebo(&file, &["delete", "size"]);
    assert!(ok && !problems(&reply).is_empty(), "{reply}");
    assert!(!read().contains("# How many."), "{}", read());

    // A result that would not parse is not written.
    let before = read();
    let (ok, said) = ebo(&file, &["replace", "main", "main = (1 +"]);
    assert!(!ok && said.contains("would not parse"), "{said}");
    assert_eq!(read(), before);
    std::fs::remove_file(file).unwrap();
}
