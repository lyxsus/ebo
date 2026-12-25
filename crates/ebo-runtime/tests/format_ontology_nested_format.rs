use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};

fn checked(source: &str, entry: Entry) -> String {
    let tree = parse(source, entry);
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
    let output = format(&tree).unwrap();
    assert_eq!(format(&parse(&output, entry)).unwrap(), output);
    output
}

#[test]
fn annotation_fields_are_compact_but_nested_properties_start_paragraphs() {
    let source = "class Person { comment \"A person\"; hasKey [name]; property name -> Text. property age -> Number. }.";
    let expected = "class Person {\n    comment \"A person\";\n    hasKey [name];\n\n    property name -> Text.\n\n    property age -> Number.\n}.\n";
    for entry in [Entry::Dataset, Entry::Program] {
        assert_eq!(checked(source, entry), expected);
        assert_eq!(checked(&source.replace('\n', "\r\n"), entry), expected);
    }
}

#[test]
fn nested_only_body_expands_without_initial_blank_line_and_ordinary_fields_stay_inline() {
    let source = "class Person { property name -> Text. property age -> Number. }.";
    let expected =
        "class Person {\n    property name -> Text.\n\n    property age -> Number.\n}.\n";
    for entry in [Entry::Dataset, Entry::Program] {
        assert_eq!(checked(source, entry), expected);
        assert_eq!(
            checked("class Person { property name; comment \"x\" }.", entry),
            "class Person { property name; comment \"x\" }.\n"
        );
        assert_eq!(
            checked("class Person { property name -> Text. }.", entry),
            "class Person {\n    property name -> Text.\n}.\n"
        );
    }
}

#[test]
fn comments_stay_with_their_fields_and_declarations() {
    let source = "class Person {\n    comment \"A person\"; # field note\n    # display name\n    property name -> Text. # name note\n    # date of birth\n    property birth -> Date.\n}.\n";
    let expected = "class Person {\n    comment \"A person\"; # field note\n\n    # display name\n    property name -> Text. # name note\n\n    # date of birth\n    property birth -> Date.\n}.\n";
    for entry in [Entry::Dataset, Entry::Program] {
        assert_eq!(checked(source, entry), expected);
        assert_eq!(
            checked(&source.replace('\n', "\r\n"), entry),
            expected.replace('\n', "\r\n")
        );
    }
}
