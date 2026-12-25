use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};

fn checked(source: &str, entry: Entry) -> String {
    let parsed = parse(source, entry);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let actual = format(&parsed).unwrap();
    assert_eq!(format(&parse(&actual, entry)).unwrap(), actual);
    assert!(
        actual.lines().all(|line| line.chars().count() <= 120),
        "{actual}"
    );
    actual
}

#[test]
fn terminal_semicolon_counts_at_exact_120_column_boundary() {
    for entry in [Entry::Dataset, Entry::Program] {
        for n in [101usize, 102] {
            let literal = format!("\"{}\"", "x".repeat(n));
            let source = format!("A {{ equivalentClass {{ comment {literal}; other \"y\" }} }}.");
            let output = checked(&source, entry);
            assert!(output.contains(&literal));
            if n == 101 {
                assert!(
                    output.contains(&format!("        comment {literal};")),
                    "{output}"
                );
                assert!(output.lines().any(|line| line.chars().count() == 120));
            } else {
                assert!(
                    output.contains(&format!("        comment\n            {literal};")),
                    "{output}"
                );
            }
        }
    }
}

#[test]
fn declaration_dot_and_body_open_also_count() {
    let first = format!("A{}", "x".repeat(50));
    let prefix = format!("class Person: {first}, ");
    let second = format!("B{}", "y".repeat(120 - prefix.len() - 1));
    let header = format!("{prefix}{second}");
    assert_eq!(header.len(), 120);
    for entry in [Entry::Dataset, Entry::Program] {
        let output = checked(&format!("{header}."), entry);
        assert!(output.starts_with("class Person:\n    "), "{output}");
        let output = checked(&format!("{header} {{ p q }}."), entry);
        assert!(output.starts_with("class Person:\n    "), "{output}");
    }
}
