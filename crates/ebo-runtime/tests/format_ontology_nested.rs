use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, parse};

const SOURCE: &str = include_str!("../../../examples/ontology/nested.ebo");

#[test]
fn nested_properties_are_lossless_contextual_facts_and_formatter_stable() {
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(SOURCE, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert_eq!(tree.root().to_string(), SOURCE);
        let nested = tree
            .root()
            .descendants()
            .filter(|node| {
                node.kind() == Kind::Fact
                    && node
                        .parent()
                        .is_some_and(|parent| parent.kind() == Kind::Fields)
            })
            .count();
        assert_eq!(nested, 4);
        let formatted = format(&tree).unwrap();
        assert_eq!(format(&parse(&formatted, entry)).unwrap(), formatted);
        assert!(
            formatted
                .lines()
                .any(|line| line.starts_with("    property name as "))
        );
        assert!(
            formatted
                .lines()
                .any(|line| line.starts_with("        comment \"Display name\""))
        );
    }
}

#[test]
fn ordinary_property_predicates_stay_fields() {
    for entry in [Entry::Dataset, Entry::Program] {
        for source in [
            "class Person { property name }.",
            "class Person { property name, other; property [a, b]; property { p q } }.",
            "Person { property name }.",
            "class Person { property \"name\" }.",
        ] {
            let tree = parse(source, entry);
            assert!(
                tree.diagnostics.is_empty(),
                "{source}: {:?}",
                tree.diagnostics
            );
            assert_eq!(
                tree.root()
                    .descendants()
                    .filter(|node| node.kind() == Kind::Fact)
                    .count(),
                1
            );
        }
    }
}

#[test]
fn invalid_nested_headers_and_terminators_refuse() {
    for entry in [Entry::Dataset, Entry::Program] {
        for source in [
            "class Person { property name -> . }.",
            "class Person { property name -> Text }.",
            "class Person { property name as Type. }.",
            "class Person { property name: Person -> Text. }.",
            "class Person { p q property name -> Text. }.",
            "class Person { property name -> Text.; }.",
            "class Person { property name { property inner -> Text. }. }.",
            "property standalone -> Text.",
        ] {
            let tree = parse(source, entry);
            assert!(!tree.diagnostics.is_empty(), "{source}");
            assert_eq!(tree.root().to_string(), source);
        }
    }
}
