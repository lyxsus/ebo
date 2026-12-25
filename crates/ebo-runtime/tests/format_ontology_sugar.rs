use ebo_runtime::lang::format;
use ebo_syntax::{Entry, Kind, parse};

const SUGAR: &str = include_str!("../../../examples/ontology/declarations.ebo");

#[test]
fn ontology_declarations_are_lossless_facts_in_both_entries() {
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(SUGAR, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert_eq!(tree.root().to_string(), SUGAR);
        let facts = tree
            .root()
            .children()
            .filter(|node| node.kind() == Kind::Fact)
            .collect::<Vec<_>>();
        assert_eq!(facts.len(), 9);
        assert!(facts.iter().all(|fact| {
            fact.first_child().unwrap().kind() == Kind::Reference
                && fact.children_with_tokens().any(|item| {
                    item.into_token()
                        .is_some_and(|token| token.kind() == Kind::Name)
                })
        }));
        let formatted = format(&tree).unwrap();
        let after = parse(&formatted, entry);
        assert!(after.diagnostics.is_empty());
        assert_eq!(format(&after).unwrap(), formatted);
    }
}

#[test]
fn contextual_heads_never_reserve_names_or_steal_existing_facts() {
    let old = "enum tags [\"literal\", \"again\"]. class name Person. datatype range Code. property domain Person. rdfs class Person. object property employer. data property title. annotation property note.";
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(old, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert!(tree.root().children().all(|fact| {
            fact.kind() == Kind::Fact
                && !fact.children_with_tokens().any(|item| {
                    item.into_token()
                        .is_some_and(|token| token.kind() == Kind::Name)
                })
        }));
    }
    let code = "enum = 1. property = 2. class = 3. datatype = 4. total = enum + property + class + datatype.";
    let tree = parse(code, Entry::Program);
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
}

#[test]
fn malformed_sugar_does_not_become_an_ordinary_fact() {
    for input in [
        "enum Role = [].",
        "enum Role = [draft, active].",
        "enum Role = [\"draft\", active].",
        "enum Role = [\"draft\",].",
        "datatype Code: xsd::string {}.",
        "datatype Code: xsd::string { xsd::minLength 1, 2 }.",
        "datatype Code: xsd::string { xsd::pattern [\"a\"] }.",
        "class Researcher: .",
        "property employer: Person -> .",
        "graph ontology { enum Role = []. }.",
    ] {
        for entry in [Entry::Dataset, Entry::Program] {
            let tree = parse(input, entry);
            assert!(!tree.diagnostics.is_empty(), "{input:?} {entry:?}");
            assert_eq!(tree.root().to_string(), input);
        }
    }
}

#[test]
fn graph_body_supports_ground_sugar_but_patterns_do_not() {
    let graph = "graph schema { enum Role = [\"a\", \"b\"]. class Person. property role: Person -> Role. }.";
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(graph, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert_eq!(
            format(&parse(&format(&tree).unwrap(), entry)).unwrap(),
            format(&tree).unwrap()
        );
    }
    let pattern = parse("p = pattern(?x) { class Person. }.", Entry::Program);
    assert!(!pattern.diagnostics.is_empty());
}

const BLOCKS: &str = include_str!("../../../examples/ontology/blocks.ebo");

#[test]
fn class_and_property_annotation_blocks_are_lossless_and_formatted() {
    for entry in [Entry::Dataset, Entry::Program] {
        let tree = parse(BLOCKS, entry);
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        assert_eq!(tree.root().to_string(), BLOCKS);
        assert_eq!(
            tree.root()
                .children()
                .filter(|node| node.kind() == Kind::Fact)
                .count(),
            8
        );
        let formatted = format(&tree).unwrap();
        let after = parse(&formatted, entry);
        assert!(after.diagnostics.is_empty());
        assert_eq!(format(&after).unwrap(), formatted);
    }
}

#[test]
fn explicit_type_lists_require_named_references_and_complete_headers() {
    for input in [
        "class Address as .",
        "class Address as \"literal\".",
        "property label as rdf::Property, .",
        "property label: Person.",
        "property label: Person, -> Text.",
        "property label: Person -> Text, .",
        "class Address: Resource, .",
        "class Address { rdfs::comment }.",
    ] {
        for entry in [Entry::Dataset, Entry::Program] {
            let tree = parse(input, entry);
            assert!(!tree.diagnostics.is_empty(), "{input:?} {entry:?}");
            assert_eq!(tree.root().to_string(), input);
        }
    }
}
