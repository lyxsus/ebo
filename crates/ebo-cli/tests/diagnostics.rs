//! `check --json` reports each error as data, and its fix can be applied.
use serde_json::Value;
use std::process::Command;

/// Run `ebo check --json` and give back the errors it prints.
fn errors(path: &std::path::Path) -> Vec<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["check", "--json"])
        .arg(path)
        .output()
        .unwrap();
    let lines = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect::<Vec<_>>()
    };
    let mut found = lines(&out.stderr);
    for report in lines(&out.stdout) {
        found.extend(report["diagnostics"].as_array().into_iter().flatten().cloned());
    }
    found
}

/// Where a line and column are, both counted from 1.
fn offset(text: &str, line: &Value, column: &Value) -> usize {
    let number = |v: &Value| usize::try_from(v.as_u64().unwrap()).unwrap();
    let start: usize = text
        .split_inclusive('\n')
        .take(number(line) - 1)
        .map(str::len)
        .sum();
    let within = text[start..]
        .char_indices()
        .nth(number(column) - 1)
        .map_or(text.len() - start, |(at, _)| at);
    start + within
}

#[test]
fn applying_the_fix_removes_the_error() {
    let cases = [
        ("...std::prelude.\ntotal = 3.\nmain = totl + 1.\n", "M003"),
        ("...std::prelude.\nmain = tensor(\"Float64\", [1])[0].\n", "M003"),
        (
            "...std::prelude.\nnn = std::nn.\nmain = nn::tensor(\"Float64\", [1])[0].\n",
            "M003",
        ),
        // The column counts characters.
        ("...std::prelude.\ntotal = 3.\nmain = [\"é\", totl].\n", "M003"),
    ];
    let dir = std::env::temp_dir().join(format!("ebo-fixes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (i, (source, code)) in cases.into_iter().enumerate() {
        let path = dir.join(format!("{i}.ebo"));
        std::fs::write(&path, source).unwrap();
        let found = errors(&path);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert_eq!(found[0]["code"], code, "{found:?}");
        let fix = &found[0]["fix"];
        let from = offset(source, &fix["line"], &fix["column"]);
        let to = offset(source, &fix["endLine"], &fix["endColumn"]);
        let mut fixed = source.to_owned();
        fixed.replace_range(from..to, fix["text"].as_str().unwrap());
        std::fs::write(&path, &fixed).unwrap();
        assert_eq!(errors(&path), Vec::<Value>::new(), "{fixed}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
