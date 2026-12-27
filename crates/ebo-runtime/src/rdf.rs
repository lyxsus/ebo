//! Typed construction of RDF graphs for hosts and native integrations.
//!
//! Inputs are RDF terms, never strings to parse. Blank nodes keep the scope
//! assigned by the caller, and the graph uses RDF set membership semantics.

use crate::view::Data;
use ebo_data::Dataset;
use oxrdf::{NamedNode, NamedOrBlankNode, Term, Triple};

/// One asserted fact in the default graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fact {
    pub subject: NamedOrBlankNode,
    pub predicate: NamedNode,
    pub object: Term,
}

impl Fact {
    /// Make a fact from already validated RDF terms.
    pub fn new(subject: NamedOrBlankNode, predicate: NamedNode, object: Term) -> Self {
        Self {
            subject,
            predicate,
            object,
        }
    }

    fn into_triple(self) -> Triple {
        Triple::new(self.subject, self.predicate, self.object)
    }
}

/// Construct a graph from typed RDF facts, preserving term values exactly.
///
/// Duplicate assertions collapse as they do in every Ebo graph. Invalid
/// subjects and predicates cannot be supplied: their Rust types enforce the
/// RDF positions before this function is called. Blank-node identities are
/// retained, so callers must use a fresh scope for independent graphs.
pub fn from_triples(facts: impl IntoIterator<Item = Fact>) -> Data {
    Data::new(
        "native RDF facts".into(),
        Dataset::from_triples(facts.into_iter().map(Fact::into_triple)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxrdf::{BlankNode, Literal};

    fn iri(value: &str) -> NamedNode {
        NamedNode::new(value).unwrap()
    }

    #[test]
    fn construction_preserves_set_and_literal_semantics() {
        let blank = BlankNode::new("scope_a").unwrap();
        let literal = Literal::new_language_tagged_literal_unchecked("colour", "EN-gb");
        let fact = Fact::new(
            NamedOrBlankNode::BlankNode(blank.clone()),
            iri("urn:predicate"),
            literal.clone().into(),
        );
        let graph = from_triples([fact.clone(), fact]);

        assert_eq!(graph.dataset.triple_count(), 1);
        let stored = graph.dataset.default_graph().triples().next().unwrap();
        assert_eq!(
            stored.subject.into_owned(),
            NamedOrBlankNode::BlankNode(blank)
        );
        assert_eq!(stored.object.into_owned(), Term::Literal(literal));
    }

    #[test]
    fn blank_labels_are_kept_within_the_supplied_scope() {
        let blank = BlankNode::new("same_label").unwrap();
        let fact = || {
            Fact::new(
                NamedOrBlankNode::BlankNode(blank.clone()),
                iri("urn:p"),
                iri("urn:o").into(),
            )
        };
        let left = from_triples([fact()]);
        let right = from_triples([fact()]);
        assert!(left.dataset.is_isomorphic_to(&right.dataset));
        assert_eq!(
            left.dataset
                .default_graph()
                .triples()
                .next()
                .unwrap()
                .subject,
            right
                .dataset
                .default_graph()
                .triples()
                .next()
                .unwrap()
                .subject
        );
    }

    #[test]
    fn quoted_objects_and_typed_literal_lexical_forms_are_retained() {
        let expected = Triple::new(
            iri("urn:quoted-subject"),
            iri("urn:quoted-predicate"),
            Literal::new_typed_literal("0007", oxrdf::vocab::xsd::INTEGER),
        );
        let fact = Fact::new(
            iri("urn:s").into(),
            iri("urn:p"),
            Term::Triple(Box::new(expected.clone())),
        );
        let graph = from_triples([fact]);
        let stored = graph.dataset.default_graph().triples().next().unwrap();
        let Term::Triple(quoted) = stored.object.into_owned() else {
            unreachable!()
        };
        assert_eq!(*quoted, expected);
        let Term::Literal(literal) = quoted.object else {
            unreachable!()
        };
        assert_eq!(literal.value(), "0007");
        assert_eq!(literal.datatype(), oxrdf::vocab::xsd::INTEGER);
    }
}
