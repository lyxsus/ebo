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
/// A source facet keeps the entire lossless tree. The scalar compiler's
/// restricted Syntax contract remains separate from source inspection.
#[derive(Clone, Debug)]
pub struct ResourceSyntax {
    root: ebo_syntax::Node,
    digest: String,
}
impl ResourceSyntax {
    pub fn expression(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("quotation exceeds 64 KiB".into());
        }
        let parsed = ebo_syntax::parse(text, ebo_syntax::Entry::Expression);
        if let Some(e) = parsed.diagnostics.first() {
            return Err(e.message.clone());
        }
        Ok(Self::new(
            parsed.root(),
            ebo_modules::content_id(text.as_bytes()),
        ))
    }

    pub fn new(root: ebo_syntax::Node, digest: String) -> Self {
        Self { root, digest }
    }
    pub fn text(&self) -> String {
        self.root.to_string()
    }
    pub fn id(&self) -> NamedNode {
        let span = self.root.text_range();
        NamedNode::new_unchecked(format!(
            "{NS}source:{}:{}:{}",
            self.digest,
            u32::from(span.start()),
            u32::from(span.end())
        ))
    }
    pub fn report(&self) -> serde_json::Value {
        let span = self.root.text_range();
        serde_json::json!({"kind":"syntax","root":self.id().as_str(),"digest":self.digest,
            "span":[u32::from(span.start()),u32::from(span.end())],"source":self.text(),
            "nodes":self.root.descendants().count()})
    }
    pub fn reflect(&self) -> Data {
        let mut facts = Vec::new();
        let root = self.id();
        let mut work = vec![(root.clone(), self.root.clone())];
        let mut next = 0;
        let iri = |name: &str| NamedNode::new_unchecked(format!("{NS}{name}"));
        while let Some((parent, node)) = work.pop() {
            facts.push(Triple::new(
                parent.clone(),
                iri("kind"),
                iri(&format!("{:?}", node.kind())),
            ));
            for (i, element) in node.children_with_tokens().enumerate() {
                next += 1;
                let id = NamedNode::new_unchecked(format!("{}:{next}", root.as_str()));
                facts.push(Triple::new(parent.clone(), iri("child"), id.clone()));
                facts.push(Triple::new(
                    id.clone(),
                    iri("index"),
                    oxrdf::Literal::from(i as i64),
                ));
                facts.push(Triple::new(
                    id.clone(),
                    iri("start"),
                    oxrdf::Literal::from(u32::from(element.text_range().start()) as i64),
                ));
                if let Some(child) = element.as_node() {
                    work.push((id, child.clone()));
                } else if let Some(token) = element.as_token() {
                    facts.push(Triple::new(
                        id.clone(),
                        iri("kind"),
                        iri(&format!("{:?}", token.kind())),
                    ));
                    facts.push(Triple::new(
                        id,
                        iri("text"),
                        oxrdf::Literal::new_simple_literal(token.text()),
                    ));
                }
            }
        }
        Data::new(
            root.as_str().to_string(),
            ebo_data::Dataset::from_triples(facts),
        )
    }
}
