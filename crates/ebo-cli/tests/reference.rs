//! `docs/model-reference.md` is the one document a model reads to write Ebo.
//! It is the primer followed by every builtin, taken from the library facts.
// The library facts are parsed by the parser that the runtime defines.
use ebo_runtime as _;
use std::{collections::BTreeSet, path::PathBuf, process::Command};

fn docs(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(name)
}

fn first_sentence(text: &str) -> &str {
    let text = text.trim();
    text.find(". ").map_or(text, |end| &text[..=end])
}

fn builtins() -> String {
    let modules: BTreeSet<&str> = ebo_modules::library::triples()
        .lines()
        .filter_map(|line| line.strip_prefix("<urn:ebo:std:")?.split_once('>'))
        .filter_map(|(iri, _)| iri.split_once('#').map(|(module, _)| module))
        .collect();
    let mut out = String::from("\n## Builtins\n\nImport a name with `{ name } = std::module.`\n");
    for module in modules {
        out.push_str(&format!("\n### std::{module}\n\n"));
        for doc in ebo_modules::library::declared(module) {
            let name = doc.signature.as_deref().unwrap_or(&doc.label);
            out.push_str(&format!("- `{name}` {}\n", first_sentence(&doc.comment)));
        }
    }
    out
}

#[test]
fn the_model_reference_is_current_short_and_true() {
    let primer = std::fs::read_to_string(docs("model-primer.md")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (i, block) in primer.split("```ebo\n").skip(1).enumerate() {
        let file = dir.path().join(format!("primer{i}.ebo"));
        std::fs::write(&file, block.split("```").next().unwrap()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["run", "--select", "result"])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "example {i}: {said}");
    }
    let text = primer + &builtins();
    // About 4 bytes to a token, so this keeps the reference under 20,000.
    assert!(text.len() < 80_000, "{} bytes", text.len());
    let file = docs("model-reference.md");
    if std::env::var("EBO_REFERENCE").is_ok_and(|v| v == "write") {
        std::fs::write(&file, &text).unwrap();
    }
    assert!(
        std::fs::read_to_string(&file).unwrap_or_default() == text,
        "model-reference.md is out of date. Run this test with EBO_REFERENCE=write"
    );
}
