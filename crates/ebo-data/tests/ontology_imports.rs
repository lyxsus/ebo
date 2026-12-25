use ebo_data::Dataset;
use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};
use oxrdf::{Literal, NamedNode, Triple, vocab::rdfs};

const SOURCE: &str = include_str!("../../../examples/ontology/imported.ebo");
const EXPLICIT: &str = include_str!("../../../examples/ontology/imported-explicit.ebo");

#[test]
fn exact_named_aliases_match_explicit_graph_and_default_is_unchanged() {
    let imported = Dataset::parse(SOURCE).unwrap();
    let explicit = Dataset::parse(EXPLICIT).unwrap();
    assert!(imported.is_isomorphic_to(&explicit));
    assert_eq!(imported.triple_count(), explicit.triple_count());
    let subject = NamedNode::new("https://schema.example.test/ns/core#Address").unwrap();
    let local_comment = NamedNode::new("https://schema.example.test/ns/core#comment").unwrap();
    let graph = imported.default_graph();
    assert!(graph.contains(&Triple::new(
        subject.clone(),
        rdfs::COMMENT,
        Literal::new_simple_literal("A mailing address")
    )));
    assert!(graph.contains(&Triple::new(
        subject,
        local_comment,
        Literal::new_simple_literal("A local annotation")
    )));
    let formatted = format(&parse(SOURCE, Entry::Dataset)).unwrap();
    assert!(
        Dataset::parse(&formatted)
            .unwrap()
            .is_isomorphic_to(&explicit)
    );
    assert!(
        Dataset::parse(&imported.to_ebo())
            .unwrap()
            .is_isomorphic_to(&explicit)
    );
    let declarations_only = Dataset::parse(
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment } from rdfs.",
    )
    .unwrap();
    assert_eq!(declarations_only.triple_count(), 0);
}

#[test]
fn scope_wide_prefix_registration_and_fail_closed_imports() {
    let prefix = ":: = <urn:local:>. rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.";
    let early = Dataset::parse(&format!(
        "import {{ comment }} from rdfs. {prefix} class A {{ comment \"x\" }}."
    ))
    .unwrap();
    let late = Dataset::parse(&format!(
        "{prefix} import {{ comment }} from rdfs. class A {{ comment \"x\" }}."
    ))
    .unwrap();
    assert!(early.is_isomorphic_to(&late));
    for source in [
        "import { comment } from absent.",
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { self } from rdfs.",
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { rdfs } from rdfs.",
    ] {
        assert!(Dataset::parse(source).is_err(), "{source}");
    }
    let mixed = format!("{SOURCE}\nvalue = 42.");
    let parsed = parse(&mixed, Entry::Program);
    assert!(
        Dataset::extract_scope(&parsed, None)
            .unwrap()
            .is_isomorphic_to(&Dataset::parse(EXPLICIT).unwrap())
    );
}

#[test]
fn inherited_import_cannot_be_shadowed_by_static_extraction() {
    use ebo_syntax::Kind;
    let parsed = parse(
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment } from rdfs. result = { comment = 2. comment }.",
        Entry::Program,
    );
    assert!(parsed.diagnostics.is_empty());
    let block = parsed
        .root()
        .descendants()
        .find(|node| node.kind() == Kind::Block)
        .unwrap();
    assert!(Dataset::extract_scope(&parsed, Some(block.text_range())).is_err());
}
