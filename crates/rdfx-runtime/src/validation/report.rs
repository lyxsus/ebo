//! The portable SHACL result graph keeps the RDF identities of focus nodes,
//! paths, values and source shapes. Detailed proofs stay in the Rust report.
use super::{Report, Result, SH};
use crate::{Ground, reason::Fault};
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple, vocab::rdf};
use rdfx_data::Dataset;

fn sh(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{SH}{local}"))
}
fn term(v: &Ground) -> Result<Term> {
    match v {
        Ground::Iri(i) => Ok(Term::NamedNode(i.as_ref().clone())),
        Ground::Other(s) => s
            .parse()
            .map_err(|e| Fault::new("V002", format!("cannot encode report term {s} ({e})"))),
    }
}

impl Report {
    pub fn as_dataset(&self) -> Result<Dataset> {
        let root = BlankNode::default();
        let mut triples = vec![
            Triple::new(root.clone(), rdf::TYPE, sh("ValidationReport")),
            Triple::new(root.clone(), sh("conforms"), Literal::from(self.conforms())),
        ];
        for issue in &self.results {
            let node = BlankNode::default();
            triples.push(Triple::new(root.clone(), sh("result"), node.clone()));
            triples.push(Triple::new(node.clone(), rdf::TYPE, sh("ValidationResult")));
            let mut property =
                |key: &str, t: Term| triples.push(Triple::new(node.clone(), sh(key), t));
            property("focusNode", term(&issue.focus)?);
            property("sourceShape", term(&issue.shape)?);
            property(
                "sourceConstraintComponent",
                NamedNode::new_unchecked(issue.component.clone()).into(),
            );
            property("resultSeverity", term(&issue.severity)?);
            if issue.messages.is_empty() {
                property(
                    "resultMessage",
                    Literal::new_simple_literal(&issue.message).into(),
                );
            } else {
                for message in &issue.messages {
                    property("resultMessage", term(message)?);
                }
            }
            if let Some(v) = &issue.path {
                property("resultPath", term(v)?);
            }
            if let Some(v) = &issue.value {
                property("value", term(v)?);
            }
            // Preserve the list or operator definition of a complex result
            // path, without importing unrelated policy triples.
            if let Some(path) = &issue.path_definition {
                for fact in path.conclusions() {
                    let [s, p, o] = &fact.triple;
                    let s = NamedOrBlankNode::try_from(term(s)?)
                        .map_err(|_| Fault::new("V001", "invalid path subject"))?;
                    let Ground::Iri(p) = p else { unreachable!() };
                    triples.push(Triple::new(s, p.as_ref().clone(), term(o)?));
                }
            }
        }
        Ok(Dataset::from_triples(triples))
    }
}
