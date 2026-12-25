use ebo_data::Dataset;
use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};
use oxrdf::{
    NamedNode, Triple,
    vocab::{rdf, rdfs, xsd},
};

const SOURCE: &str = include_str!("../../../examples/ontology/nested.ebo");
const EXPLICIT: &str = include_str!("../../../examples/ontology/nested-explicit.ebo");
fn term(name: &str) -> NamedNode {
    NamedNode::new(format!("https://schema.example.test/ns/core#{name}")).unwrap()
}

#[test]
fn nested_properties_emit_exact_global_rdf_without_hidden_association() {
    let nested = Dataset::parse(SOURCE).unwrap();
    let explicit = Dataset::parse(EXPLICIT).unwrap();
    assert!(nested.is_isomorphic_to(&explicit));
    assert_eq!(nested.triple_count(), explicit.triple_count());
    let graph = nested.default_graph();
    assert!(graph.contains(&Triple::new(term("name"), rdfs::DOMAIN, term("Person"))));
    assert!(graph.contains(&Triple::new(term("nickname"), rdfs::RANGE, xsd::STRING)));
    assert!(graph.contains(&Triple::new(term("groupedOnly"), rdf::TYPE, rdf::PROPERTY)));
    for name in ["address", "groupedOnly"] {
        assert!(!graph.contains(&Triple::new(term(name), rdfs::DOMAIN, term("Person"))));
    }
    assert!(!graph.contains(&Triple::new(term("Person"), term("property"), term("name"))));
    assert!(graph.contains(&Triple::new(
        term("Person"),
        term("property"),
        term("oldTerm")
    )));
    assert!(
        graph
            .triples()
            .all(|triple| !graph.origins(triple).is_empty())
    );
    let formatted = format(&parse(SOURCE, Entry::Dataset)).unwrap();
    assert!(
        Dataset::parse(&formatted)
            .unwrap()
            .is_isomorphic_to(&explicit)
    );
    assert!(
        Dataset::parse(&nested.to_ebo())
            .unwrap()
            .is_isomorphic_to(&explicit)
    );
}

#[test]
fn nested_named_graph_and_mixed_program_preserve_graph_identity() {
    let prefix = ":: = <urn:local:>. owl:: = <http://www.w3.org/2002/07/owl#>. rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.";
    let nested = format!(
        "{prefix} graph ontology {{ class Person {{ property name -> Text. property grouped {{ rdfs::comment \"x\" }}. }}. }}."
    );
    let explicit = format!(
        "{prefix} graph ontology {{ Person: owl::Class. name: rdf::Property {{ rdfs::domain Person; rdfs::range Text }}. grouped: rdf::Property {{ rdfs::comment \"x\" }}. }}."
    );
    let dataset = Dataset::parse(&nested).unwrap();
    let expected = Dataset::parse(&explicit).unwrap();
    assert!(dataset.is_isomorphic_to(&expected));
    assert_eq!(dataset.default_graph().triples().len(), 0);
    assert_eq!(dataset.named_graphs().len(), 1);
    let mixed = format!("{nested} answer = 42.");
    assert!(
        Dataset::extract(&mixed)
            .unwrap()
            .is_isomorphic_to(&expected)
    );
}
