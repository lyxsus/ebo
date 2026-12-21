//! The independent verifier and the RDF runtime share one inert source reader.
use crate::view::Data;
pub use ebo_code::source::{Expression, Form, MAX_BYTES, MAX_NODES, NS};
use oxrdf::{NamedNode, Triple};
use std::ops::Deref;

#[derive(Clone, Debug)]
pub struct Syntax(ebo_code::source::Syntax);

impl Deref for Syntax {
    type Target = ebo_code::source::Syntax;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Syntax {
    pub fn parse(source: &str) -> Result<Self, String> {
        ebo_code::source::Syntax::parse(source).map(Self)
    }
    pub fn reflect(&self) -> Data {
        let rows = self.rows().into_iter().map(|row| {
            let [s, p, o] = row.map(NamedNode::new_unchecked);
            Triple::new(s, p, o)
        });
        Data::new(
            format!("syntax@{}", self.digest()),
            ebo_data::Dataset::from_triples(rows),
        )
    }
}
