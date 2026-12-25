use ebo_data::Dataset;
use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};
use oxrdf::{
    NamedNode, TermRef, Triple,
    vocab::{rdf, rdfs, xsd},
};

const PREFIX: &str = ":: = <urn:example:ontology:>. rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>. rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. owl:: = <http://www.w3.org/2002/07/owl#>. xsd:: = <http://www.w3.org/2001/XMLSchema#>.";
const SUGAR: &str = include_str!("../../../examples/ontology/declarations.ebo");
const EXPLICIT: &str = include_str!("../../../examples/ontology/explicit.ebo");

fn load(text: &str) -> Dataset {
    Dataset::parse(&format!("{PREFIX}\n{text}")).unwrap()
}

fn resource(name: &str) -> NamedNode {
    NamedNode::new(format!("urn:example:ontology:{name}")).unwrap()
}

#[test]
fn explicit_schema_is_exactly_isomorphic() {
    let sugar = Dataset::parse(SUGAR).unwrap();
    let explicit = Dataset::parse(EXPLICIT).unwrap();
    assert!(sugar.is_isomorphic_to(&explicit));
    assert_eq!(sugar.triple_count(), explicit.triple_count());
    assert_eq!(sugar.blank_count(), explicit.blank_count());
    assert_eq!(sugar.blank_count(), 12);
    let graph = sugar.default_graph();
    assert!(graph.contains(&Triple::new(
        resource("Researcher"),
        rdfs::SUB_CLASS_OF,
        resource("Person")
    )));
    assert!(graph.contains(&Triple::new(resource("employer"), rdf::TYPE, rdf::PROPERTY)));
    assert!(graph.contains(&Triple::new(
        resource("employer"),
        rdfs::DOMAIN,
        resource("Researcher")
    )));
    assert!(graph.contains(&Triple::new(
        resource("role"),
        rdfs::RANGE,
        resource("Role")
    )));
    assert!(graph.contains(&Triple::new(resource("Slug"), rdf::TYPE, rdfs::DATATYPE)));
    assert!(
        graph
            .triples()
            .all(|triple| !graph.origins(triple).is_empty())
    );
}

#[test]
fn standard_rdf_lists_not_repeated_values_and_no_hidden_inference() {
    let sugar = load("enum Role = [\"reader\", \"editor\"].");
    let explicit = load("Role: rdfs::Datatype { owl::oneOf [\"reader\", \"editor\"] }.");
    let repeated = load("Role: rdfs::Datatype { owl::oneOf \"reader\", \"editor\" }.");
    let reverse = load("Role: rdfs::Datatype { owl::oneOf [\"editor\", \"reader\"] }.");
    assert!(sugar.is_isomorphic_to(&explicit));
    assert!(!sugar.is_isomorphic_to(&repeated));
    assert!(!sugar.is_isomorphic_to(&reverse));
    assert_eq!(sugar.triple_count(), 6);
    let graph = load(
        "class Person. class Researcher: Person. property title: Researcher -> xsd::string. ada: Researcher { title \"test\" }.",
    );
    assert!(!graph.default_graph().contains(&Triple::new(
        resource("ada"),
        rdf::TYPE,
        resource("Person")
    )));
    assert!(graph.default_graph().contains(&Triple::new(
        resource("title"),
        rdfs::RANGE,
        xsd::STRING
    )));
}

#[test]
fn named_graphs_mixed_program_extraction_and_roundtrip() {
    let sugar = load(
        "graph ontology { enum Role = [\"a\", \"b\"]. class Person. property role: Person -> Role. }.",
    );
    let explicit = load(
        "graph ontology { Role: rdfs::Datatype { owl::oneOf [\"a\", \"b\"] }. Person: owl::Class. role: rdf::Property { rdfs::domain Person; rdfs::range Role }. }.",
    );
    assert!(sugar.is_isomorphic_to(&explicit));
    assert_eq!(sugar.named_graphs().len(), 1);
    assert_eq!(sugar.default_graph().triples().len(), 0);
    let mixed = format!("{PREFIX}\nenum Role = [\"reader\", \"editor\"].\nanswer = 42.");
    let parsed = parse(&mixed, Entry::Program);
    let data = Dataset::extract_scope(&parsed, None).unwrap();
    assert!(data.is_isomorphic_to(&load(
        "Role: rdfs::Datatype { owl::oneOf [\"reader\", \"editor\"] }."
    )));
    assert!(Dataset::parse(&mixed).is_err());
    let formatted = format(&parse(SUGAR, Entry::Dataset)).unwrap();
    let source = Dataset::parse(SUGAR).unwrap();
    assert!(source.is_isomorphic_to(&Dataset::parse(&formatted).unwrap()));
    assert!(source.is_isomorphic_to(&Dataset::parse(&source.to_ebo()).unwrap()));
}

#[test]
fn bounded_explicit_facet_types_and_unknown_facets_fail_closed() {
    for text in [
        "datatype Code: xsd::string { xsd::unknown 1 }.",
        "datatype Code: xsd::string { xsd::minLength -1 }.",
        "datatype Code: xsd::string { xsd::minLength 1.5 }.",
        "datatype Code: xsd::string { xsd::minLength \"abc\"^^xsd::integer }.",
        "datatype Code: xsd::string { xsd::pattern 1 }.",
        "datatype Code: xsd::string { xsd::minLength 1; xsd::minLength 2 }.",
        "datatype Code: xsd::boolean { xsd::minInclusive 0 }.",
        "datatype Code: xsd::integer { xsd::minInclusive 1.5 }.",
        "datatype Code: xsd::integer { xsd::minInclusive \"bad\"^^xsd::integer }.",
        "datatype Code: xsd::decimal { xsd::maxInclusive 1e3 }.",
    ] {
        let error = Dataset::parse(&format!("{PREFIX}\n{text}")).unwrap_err();
        assert_eq!(error.code, "D001", "{text}");
    }
    let decimal = load(
        "datatype Price: xsd::decimal { xsd::minInclusive 0.00; xsd::maxExclusive 123456789012345678901234567890.99 }.",
    );
    let explicit = load(
        "Price: rdfs::Datatype { owl::onDatatype xsd::decimal; owl::withRestrictions [{ xsd::minInclusive 0.00 }, { xsd::maxExclusive 123456789012345678901234567890.99 }] }.",
    );
    assert!(decimal.is_isomorphic_to(&explicit));
    assert!(
        decimal
            .default_graph()
            .triples()
            .any(|triple| match triple.object {
                TermRef::Literal(literal) => literal.value() == "123456789012345678901234567890.99",
                _ => false,
            })
    );
}

const BLOCKS: &str = include_str!("../../../examples/ontology/blocks.ebo");
const BLOCKS_EXPLICIT: &str = include_str!("../../../examples/ontology/blocks-explicit.ebo");

#[test]
fn default_namespace_and_explicit_types_preserve_exact_rdf_identity() {
    let source = Dataset::parse(BLOCKS).unwrap();
    let explicit = Dataset::parse(BLOCKS_EXPLICIT).unwrap();
    assert!(source.is_isomorphic_to(&explicit));
    let graph = source.default_graph();
    let iri =
        |name: &str| NamedNode::new(format!("https://schema.example.test/ns/core#{name}")).unwrap();
    let owl = |name: &str| NamedNode::new(format!("http://www.w3.org/2002/07/owl#{name}")).unwrap();
    let schema = |name: &str| NamedNode::new(format!("https://schema.org/{name}")).unwrap();
    assert!(graph.contains(&Triple::new(iri("Address"), rdf::TYPE, owl("Class"))));
    assert!(!graph.contains(&Triple::new(iri("Address"), rdf::TYPE, rdfs::CLASS)));
    assert!(graph.contains(&Triple::new(iri("Label"), rdf::TYPE, rdfs::CLASS)));
    assert!(!graph.contains(&Triple::new(iri("Label"), rdf::TYPE, owl("Class"))));
    assert!(graph.contains(&Triple::new(iri("Descriptor"), rdf::TYPE, rdfs::CLASS)));
    assert!(graph.contains(&Triple::new(iri("Descriptor"), rdf::TYPE, owl("Class"))));
    assert!(graph.contains(&Triple::new(
        iri("street"),
        rdf::TYPE,
        owl("DatatypeProperty")
    )));
    assert!(!graph.contains(&Triple::new(iri("street"), rdf::TYPE, rdf::PROPERTY)));
    assert!(graph.contains(&Triple::new(iri("postcode"), rdf::TYPE, rdf::PROPERTY)));
    assert!(graph.contains(&Triple::new(
        iri("postcode"),
        rdf::TYPE,
        owl("FunctionalProperty")
    )));
    assert!(graph.contains(&Triple::new(
        iri("street"),
        schema("domainIncludes"),
        iri("Address")
    )));
    assert!(!graph.contains(&Triple::new(iri("street"), rdfs::DOMAIN, iri("Address"))));
    assert!(graph.contains(&Triple::new(
        iri("postcode"),
        schema("rangeIncludes"),
        iri("Text")
    )));
    assert!(!graph.triples().any(|triple| triple.subject.to_string()
        == iri("postcode").to_string()
        && triple.predicate == rdfs::DOMAIN));
    for kind in ["Resource", "Address"] {
        assert!(graph.contains(&Triple::new(iri("related"), rdfs::DOMAIN, iri(kind))));
        assert!(graph.contains(&Triple::new(iri("related"), rdfs::RANGE, iri(kind))));
    }
    let prefix_form = Dataset::parse(
        BLOCKS
            .replace("class Address:", "class ::Address:")
            .as_str(),
    )
    .unwrap();
    assert!(source.is_isomorphic_to(&prefix_form));
    assert!(source.is_isomorphic_to(&Dataset::parse(&source.to_ebo()).unwrap()));
}

#[test]
fn annotation_bodies_and_program_static_facet_are_exact() {
    let source = Dataset::parse(BLOCKS).unwrap();
    let mixed = format!("{BLOCKS}\nanswer = 42.");
    let parsed = parse(&mixed, Entry::Program);
    assert!(
        Dataset::extract_scope(&parsed, None)
            .unwrap()
            .is_isomorphic_to(&source)
    );
    let formatted = format(&parse(BLOCKS, Entry::Dataset)).unwrap();
    assert!(
        Dataset::parse(&formatted)
            .unwrap()
            .is_isomorphic_to(&source)
    );
    let ordinary = load("rdfs class Person. object property employer.");
    assert!(ordinary.default_graph().contains(&Triple::new(
        resource("rdfs"),
        resource("class"),
        resource("Person")
    )));
    assert!(ordinary.default_graph().contains(&Triple::new(
        resource("object"),
        resource("property"),
        resource("employer")
    )));
}
