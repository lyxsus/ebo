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
        Self::parse(text, ebo_syntax::Entry::Expression)
    }

    pub fn program(text: &str) -> Result<Self, String> {
        let program = Self::parse(text, ebo_syntax::Entry::Program)?;
        if program.root.descendants_with_tokens().count() > 3000 {
            return Err("program syntax node budget exceeded".into());
        }
        Ok(program)
    }

    fn parse(text: &str, entry: ebo_syntax::Entry) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("quotation exceeds 64 KiB".into());
        }
        let parsed = ebo_syntax::parse(text, entry);
        if let Some(e) = parsed.diagnostics.first() {
            return Err(e.message.clone());
        }
        Ok(Self::new(
            parsed.root(),
            ebo_modules::content_id(text.as_bytes()),
        ))
    }

    /// Decode the full lossless program projection, not a semantic IR. Every
    /// token and edge must match a fresh parse, including content identity.
    pub fn from_program_graph(data: &Data) -> Result<Self, String> {
        use oxrdf::{NamedOrBlankNodeRef, TermRef};
        use std::collections::BTreeMap;
        let d = &data.dataset;
        if d.named_graphs().len() != 0 || d.triple_count() > 16384 {
            return Err("program syntax graph exceeds scope".into());
        }
        let mut starts = BTreeMap::new();
        let mut texts = BTreeMap::new();
        let mut bytes = 0usize;
        for t in d.default_graph().triples() {
            let NamedOrBlankNodeRef::NamedNode(s) = t.subject else {
                return Err("program syntax requires named nodes".into());
            };
            if t.predicate.as_str() == format!("{NS}start") {
                let TermRef::Literal(v) = t.object else {
                    return Err("invalid source offset".into());
                };
                let n = v
                    .value()
                    .parse::<usize>()
                    .map_err(|_| "invalid source offset")?;
                if starts.insert(s.as_str().to_owned(), n).is_some() {
                    return Err("duplicate source offset".into());
                }
            } else if t.predicate.as_str() == format!("{NS}text") {
                let TermRef::Literal(v) = t.object else {
                    return Err("invalid token text".into());
                };
                bytes = bytes.saturating_add(v.value().len());
                if bytes > MAX_BYTES {
                    return Err("source token byte budget exceeded".into());
                }
                if texts
                    .insert(s.as_str().to_owned(), v.value().to_owned())
                    .is_some()
                {
                    return Err("duplicate token text".into());
                }
            }
        }
        let mut tokens = BTreeMap::new();
        for (id, text) in texts {
            let at = starts.get(&id).ok_or("token lacks offset")?;
            if text.is_empty() || tokens.insert(*at, text).is_some() {
                return Err("empty or overlapping token".into());
            }
        }
        let mut text = String::new();
        for (at, part) in tokens {
            if at != text.len() || text.len().saturating_add(part.len()) > MAX_BYTES {
                return Err("non-contiguous or excessive source tokens".into());
            }
            text.push_str(&part);
        }
        let tree = Self::program(&text)?;
        let fresh = tree.reflect();
        if fresh.dataset.triple_count() != d.triple_count()
            || !fresh
                .dataset
                .default_graph()
                .triples()
                .all(|t| d.default_graph().contains(t))
        {
            return Err("malformed or stale program syntax graph".into());
        }
        Ok(tree)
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
