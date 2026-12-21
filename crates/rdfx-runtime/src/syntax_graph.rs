//! The independent verifier and the RDF runtime share one inert source reader.
use crate::view::Data;
use oxrdf::{NamedNode, Triple};
pub use rdfx_code::source::{Expression, Form, MAX_BYTES, MAX_NODES, NS};
use std::ops::Deref;

#[derive(Clone, Debug)]
pub struct Syntax(rdfx_code::source::Syntax);

impl Deref for Syntax {
    type Target = rdfx_code::source::Syntax;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Syntax {
    pub fn parse(source: &str) -> Result<Self, String> {
        rdfx_code::source::Syntax::parse(source).map(Self)
    }
    pub fn reflect(&self) -> Data {
        let rows = self.rows().into_iter().map(|row| {
            let [s, p, o] = row.map(NamedNode::new_unchecked);
            Triple::new(s, p, o)
        });
        Data::new(
            format!("syntax@{}", self.digest()),
            rdfx_data::Dataset::from_triples(rows),
        )
    }
}
