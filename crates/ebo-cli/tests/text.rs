//! Text functions, through the executable.
#[allow(dead_code)]
mod common;
use common::{failure, invoke, put, report};
use serde_json::json;
use tempfile::tempdir;

#[test]
fn regex_matches_carry_text_positions_and_groups() {
    let dir = tempdir().unwrap();
    let file = put(
        dir.path(),
        "main.ebo",
        r#"...std::text.
        found = findRegex("Grenze ≤ 12.5 mg, max 30 mg/kg", "([0-9.]+) mg(/kg)?").
        none = findRegex("abc", "[0-9]").
        empty = findRegex("é", "").
        "#,
    );
    let v = &report(dir.path(), &file, &["run", "--checked", "--json"])["values"];
    assert_eq!(
        v["found"],
        json!([
            {"text": "12.5 mg", "start": 9, "end": 16, "groups": ["12.5", ""]},
            {"text": "30 mg/kg", "start": 22, "end": 30, "groups": ["30", "/kg"]}
        ])
    );
    assert_eq!(v["none"], json!([]));
    assert_eq!(v["empty"][1]["start"], 1);
    let bad = put(
        dir.path(),
        "bad.ebo",
        "x = std::text::findRegex(\"a\", \"(\").",
    );
    failure(invoke(dir.path(), &bad, &["run"]), "regex");
}

#[test]
fn a_tokenizer_returns_parallel_lists_without_its_first_group() {
    let dir = tempdir().unwrap();
    let file = put(
        dir.path(),
        "main.ebo",
        r#"...std::text.
        found = lexRegex("é ab 12", "([ ]+)|([0-9]+)|([^ ]+)").
        "#,
    );
    let v = &report(dir.path(), &file, &["run", "--checked", "--json"])["values"];
    assert_eq!(
        v["found"],
        json!({"groups": [2, 2, 1], "texts": ["é", "ab", "12"], "starts": [0, 2, 5], "ends": [1, 4, 7]})
    );
}
