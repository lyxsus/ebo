use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};

fn checked(source: &str, entry: Entry) -> String {
    let parsed = parse(source, entry);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let actual = format(&parsed).unwrap();
    assert_eq!(format(&parse(&actual, entry)).unwrap(), actual);
    actual
}

fn repeated_values() -> Vec<String> {
    (0..8)
        .map(|index| format!("\"value_{index:02}_abcdefghijklmnopqrstuvwxyz\""))
        .collect()
}

#[test]
fn repeated_owl_one_of_objects_wrap_without_rewriting_to_a_collection() {
    let values = repeated_values();
    let source = format!(
        "Status: rdfs::Datatype {{ owl::oneOf {} }}.",
        values.join(", ")
    );
    let expected = format!(
        "Status: rdfs::Datatype {{\n    owl::oneOf\n        {}\n}}.\n",
        values.join(",\n        ")
    );
    for entry in [Entry::Dataset, Entry::Program] {
        let actual = checked(&source, entry);
        assert_eq!(actual, expected);
        assert!(actual.lines().all(|line| line.chars().count() <= 120));
        assert!(!actual.contains('['));
    }
}

#[test]
fn nested_anonymous_values_keep_continuation_indentation_and_comments() {
    let values = repeated_values();
    let source = format!(
        "Status: rdfs::Datatype {{ owl::equivalentClass {{ owl::oneOf {}, # first group\n {} }} }}.",
        values[..4].join(", "),
        values[4..].join(", ")
    );
    for entry in [Entry::Dataset, Entry::Program] {
        let actual = checked(&source, entry);
        assert!(
            actual.contains("        owl::oneOf\n            \"value_00_"),
            "{actual}"
        );
        assert!(
            actual.contains("\", # first group\n            \"value_04_"),
            "{actual}"
        );
        assert!(actual.lines().all(|line| line.chars().count() <= 120));
        assert!(actual.ends_with("    }\n}.\n"));
    }
}

#[test]
fn multiline_repeated_anonymous_objects_keep_nested_indent() {
    let source = "A { p { label \"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\"; note \"x\" }, { label \"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\"; note \"y\" }, { label \"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz\"; note \"z\" } }.";
    for entry in [Entry::Dataset, Entry::Program] {
        let actual = checked(source, entry);
        assert!(actual.contains("    p\n        {"), "{actual}");
        assert!(
            actual.lines().all(|line| line.chars().count() <= 120),
            "{actual}"
        );
        assert!(!actual.contains('['));
    }
}

#[test]
fn long_class_parent_sequences_wrap_and_short_fields_do_not_change() {
    let parents: Vec<_> = (0..6)
        .map(|n| format!("example::Parent{n}ABCDEFGHIJKLMNOPQRSTUVWXYZ"))
        .collect();
    let source = format!("class Person: {}.", parents.join(", "));
    let expected = format!("class Person:\n    {}.\n", parents.join(",\n    "));
    for entry in [Entry::Dataset, Entry::Program] {
        assert_eq!(checked(&source, entry), expected);
        assert_eq!(
            checked("A { p \"a\", \"b\"; q \"c\" }.", entry),
            "A { p \"a\", \"b\"; q \"c\" }.\n"
        );
    }
}

#[test]
fn long_literals_preserve_spelling_and_iris_are_never_split() {
    let literal = format!("\"{}\"", "x".repeat(140));
    let iri = format!("<urn:example:{}>", "x".repeat(140));
    let source = format!("A {{ p {literal}, {iri} }}.");
    for entry in [Entry::Dataset, Entry::Program] {
        let actual = checked(&source, entry);
        assert!(ebo_syntax::normalize_string_continuations(&actual).contains(&literal));
        assert!(actual.contains(&iri));
        assert!(actual.contains("\\\n"));
    }
}
