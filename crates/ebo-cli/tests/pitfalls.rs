//! What models tripped over while writing Ebo, so that it stays fixed.
use std::process::Command;

/// Run a program and give back what it prints, errors included.
fn run(name: &str, source: &str) -> String {
    let file = std::env::temp_dir().join(format!("ebo-{name}-{}.ebo", std::process::id()));
    std::fs::write(&file, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(file).unwrap();
    String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
}

#[test]
fn at_gives_the_element_of_a_list() {
    let said = run(
        "at",
        "{ at } = std::collections.\n{ upper, parseInt } = std::text.\n\
         a = at([(w: 1)], 0).\nb = upper(at([\"ab\"], 0)).\nc = parseInt(at([\"31\"], 0)) + 1.\n",
    );
    assert_eq!(said, "a = (w: 1)\nb = \"AB\"\nc = 32\n");
}

#[test]
fn plus_joins_two_strings() {
    let said = run(
        "strings",
        "add(a, b) = a + b.\na = \"a\" + \"b\".\nc = add(\"a\", \"b\").\n",
    );
    assert_eq!(said, "a = \"ab\"\nc = \"ab\"\n");
}

#[test]
fn errors_say_what_to_write_instead() {
    let said = run("field", "r = (key: 1, items: [2]).\nv = r::values.\n");
    assert!(
        said.contains("missing field values: the record has"),
        "{said}"
    );
    assert!(said.contains("items") && said.contains("key"), "{said}");
    let said = run("join", "a = \"a\" + 2.\n");
    assert!(said.contains("concat(a, b)"), "{said}");
    let said = run("joined", "add(a, b) = a + b.\nc = add(\"a\", 2).\n");
    assert!(said.contains("concat(a, b)"), "{said}");
    let said = run("escape", "w = \"\\d\".\n");
    assert!(
        said.contains("write a backslash of a pattern twice"),
        "{said}"
    );
}
