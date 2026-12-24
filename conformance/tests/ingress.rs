//! Boundary tests for the Turtle reader used by the Rust evaluator.
use ebo_runtime as _;
use oxrdf::{Term, Triple};
use oxttl::TurtleParser;
use std::collections::HashSet;

fn read(input: &str) -> Vec<Triple> {
    TurtleParser::new()
        .for_slice(input)
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn the_review_snapshot_is_in_the_ground_iri_fragment() {
    let rows = read(include_str!("../../examples/review.ttl"));
    assert_eq!(rows.len(), 33);
    assert_eq!(rows.iter().collect::<HashSet<_>>().len(), 33);
    assert!(
        rows.iter()
            .all(|t| t.subject.is_named_node() && t.object.is_named_node())
    );
}

#[test]
fn source_occurrences_terms_and_values_have_different_identities() {
    let rows = read(include_str!("../identity.ttl"));
    let lexemes: Vec<_> = rows
        .iter()
        .map(|t| match &t.object {
            Term::Literal(literal) => literal.value(),
            _ => panic!("expected literal"),
        })
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows.iter().collect::<HashSet<_>>().len(), 2);
    assert_eq!(lexemes.iter().filter(|s| **s == "01").count(), 1);
    assert_eq!(lexemes.iter().filter(|s| **s == "1").count(), 2);
    assert!(lexemes.iter().all(|s| s.parse::<i32>() == Ok(1)));
}

#[test]
fn independent_blank_labels_need_a_load_scope() {
    let input = "_:room <urn:p> <urn:a>, <urn:b> .";
    let a = read(input);
    let b = read(input);
    assert_eq!(a[0].subject, a[1].subject);
    // The reader preserves source labels, even across independent parses.
    assert_eq!(a[0].subject, b[0].subject);
    let scoped: HashSet<_> = [a, b]
        .iter()
        .enumerate()
        .flat_map(|(scope, triples)| triples.iter().map(move |t| (scope, t.subject.clone())))
        .collect();
    assert_eq!(scoped.len(), 2);
}

#[test]
fn never_publish_a_well_formed_prefix_as_a_complete_snapshot() {
    let mut input = TurtleParser::new().for_slice("<urn:a> <urn:b> <urn:c> . <urn:bad> <urn:p> ");
    assert!(input.next().unwrap().is_ok());
    assert!(input.collect::<Result<Vec<_>, _>>().is_err());
}

#[test]
fn relative_iris_need_a_base_supplied_by_turtle_or_the_host() {
    let data = "<bo> <urn:works> <lab> .";
    assert!(TurtleParser::new().for_slice(data).next().unwrap().is_err());
    let triple = TurtleParser::new()
        .with_base_iri("https://example.org/")
        .unwrap()
        .for_slice(data)
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(triple.subject.to_string(), "<https://example.org/bo>");
}
