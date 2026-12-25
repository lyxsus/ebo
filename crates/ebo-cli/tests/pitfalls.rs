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
