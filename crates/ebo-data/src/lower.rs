use crate::{Dataset, Graph};
use ebo_core::{Iri, Vocabularies};
use ebo_syntax::{Diagnostic, Entry, Kind, Node, Parse, TextRange, Token};
use oxrdf::{
    BaseDirection, BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, Term, Triple,
    vocab::{rdf, xsd},
};
use std::{cell::Cell, collections::HashMap, sync::Arc};

type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Default)]
struct Loader {
    vocabularies: Vocabularies,
    resolved: Resolved,
    labels: HashMap<String, BlankNode>,
    blank_count: usize,
}

/// The terms of names that a program resolved, in the order of the source.
/// Loading a graph asks for them in nearly the same order.
#[derive(Default)]
struct Resolved {
    terms: Vec<(TextRange, Iri)>,
    next: Cell<usize>,
}

impl Resolved {
    fn new(mut terms: Vec<(TextRange, Iri)>) -> Self {
        let place = |(range, _): &(TextRange, Iri)| (range.start(), range.end());
        if !terms.is_sorted_by_key(place) {
            terms.sort_by_key(place);
        }
        let next = Cell::new(0);
        Self { terms, next }
    }

    fn get(&self, range: TextRange) -> Option<&Iri> {
        let place = |range: TextRange| (range.start(), range.end());
        let next = self.next.get();
        let at = if self.terms.get(next).is_some_and(|(r, _)| *r == range) {
            next
        } else {
            let found = |(r, _): &(TextRange, Iri)| place(*r).cmp(&place(range));
            self.terms.binary_search_by(found).ok()?
        };
        self.next.set(at + 1);
        Some(&self.terms[at].1)
    }
}

pub(super) fn lower(parsed: &Parse, resource: &str) -> Result<Dataset> {
    if let Some(error) = parsed.diagnostics.first() {
        return Err(error.clone());
    }
    let root = parsed.root();
    if parsed.entry() != Entry::Dataset {
        return Err(Diagnostic {
            code: "D001",
            range: root.text_range(),
            message: "data loading requires the dataset entry".into(),
        });
    }

    let mut loader = Loader::default();
    for node in root.children().filter(|n| n.kind() == Kind::Namespace) {
        loader.vocabularies.declare(&node)?;
    }
    loader.vocabularies.seed(resource);
    statements(loader, root.children())
}

impl Dataset {
    /// Read the static dataset facet of a mixed resource. This entry point
    /// has no linker, host reader, evaluator or capabilities. The strict data
    /// entry remains separate and continues to reject all declarations.
    pub fn extract(source: &str) -> Result<Self> {
        let parsed = ebo_syntax::parse(source, Entry::Program);
        Self::extract_scope(&parsed, None)
    }

    pub fn extract_scope(parsed: &Parse, scope: Option<TextRange>) -> Result<Self> {
        Self::extract_at(parsed, scope, &ebo_core::resource_iri(""))
    }
    pub fn extract_at(parsed: &Parse, scope: Option<TextRange>, resource: &str) -> Result<Self> {
        if let Some(d) = parsed.diagnostics.first() {
            return Err(d.clone());
        }
        let root = parsed.root();
        if parsed.entry() != Entry::Program {
            return Err(Diagnostic {
                code: "D001",
                range: root.text_range(),
                message: "resource extraction requires the program entry".into(),
            });
        }
        let body = if let Some(range) = scope {
            root.descendants()
                .find(|n| n.kind() == Kind::Block && n.text_range() == range)
                .ok_or_else(|| Diagnostic {
                    code: "D001",
                    range,
                    message: "expected the lexical resource scope".into(),
                })?
        } else {
            root
        };
        let mut loader = Loader::default();
        let chain = body
            .ancestors()
            .filter(|p| matches!(p.kind(), Kind::Root | Kind::Block))
            .collect::<Vec<_>>();
        for scope in chain.into_iter().rev() {
            for declaration in scope.children().filter(|n| n.kind() == Kind::Namespace) {
                loader.vocabularies.declare(&declaration)?;
            }
        }
        loader.vocabularies.seed(resource);
        statements(
            loader,
            body.children()
                .filter(|n| matches!(n.kind(), Kind::Fact | Kind::NamedGraph)),
        )
    }

    /// Reuse the data reader's lexical rules for a ground program constant.
    /// Blank labels have no identity outside their source graph. Patterns
    /// must use a logical variable to bind one.
    pub fn constant(node: &Node, resolved: HashMap<TextRange, Iri>) -> Result<Term> {
        if !matches!(node.kind(), Kind::Literal | Kind::Triple)
            || node
                .descendants()
                .filter(|n| n.kind() == Kind::Reference)
                .any(|n| !resolved.contains_key(&n.text_range()))
        {
            return Err(Diagnostic {
                code: "D001",
                range: node.text_range(),
                message: "expected a resolved ground literal or quoted triple".into(),
            });
        }
        Loader {
            resolved: Resolved::new(resolved.into_iter().collect()),
            ..Loader::default()
        }
        .term(node)
    }

    /// Expand graph syntax from a checked program with its lexical RDF names
    /// already resolved by the caller. A missing name never triggers I/O.
    pub fn from_program(
        parsed: &Parse,
        body: Option<TextRange>,
        resolved: Vec<(TextRange, Iri)>,
    ) -> Result<Self> {
        if let Some(d) = parsed.diagnostics.first() {
            return Err(d.clone());
        }
        let root = parsed.root();
        let invalid = || Diagnostic {
            code: "D001",
            range: root.text_range(),
            message: "expected a program and a valid graph body".into(),
        };
        if parsed.entry() != Entry::Program {
            return Err(invalid());
        }
        let scope = if let Some(range) = body {
            root.descendants()
                .find(|n| n.kind() == Kind::GraphBody && n.text_range() == range)
                .ok_or_else(invalid)?
        } else {
            root
        };
        let loader = Loader {
            resolved: Resolved::new(resolved),
            ..Loader::default()
        };
        statements(
            loader,
            scope
                .children()
                .filter(|n| matches!(n.kind(), Kind::Fact | Kind::NamedGraph)),
        )
    }
}

fn statements(mut loader: Loader, nodes: impl Iterator<Item = Node>) -> Result<Dataset> {
    let mut dataset = Dataset::default();
    for node in nodes {
        match node.kind() {
            Kind::Namespace => (),
            Kind::Fact => loader.fact(&node, &mut dataset.graphs[&GraphName::DefaultGraph])?,
            Kind::NamedGraph => {
                let name = loader.resource(&node.first_child().unwrap())?;
                let graph = dataset.graphs.entry(name.into()).or_default();
                for fact in node.last_child().unwrap().children() {
                    loader.fact(&fact, graph)?;
                }
            }
            _ => unreachable!("checked dataset statement"),
        }
    }
    dataset.blank_count = loader.blank_count;
    Ok(dataset)
}

impl Graph {
    fn assert(&mut self, triple: Triple, origin: &Node) {
        self.insert(triple, &[origin.text_range()]);
    }
}

impl Loader {
    fn iri(&self, node: &Node) -> Result<NamedNode> {
        if let Some(iri) = self.resolved.get(node.text_range()) {
            return Ok(iri.as_ref().clone());
        }
        Ok(Arc::unwrap_or_clone(self.vocabularies.resolve(node)?.value))
    }

    fn fresh(&mut self) -> BlankNode {
        self.blank_count += 1;
        BlankNode::default()
    }

    // One label table spans every graph, graph name and quoted triple in
    // this load. Source labels never become persistent blank identifiers.
    fn resource(&mut self, node: &Node) -> Result<NamedOrBlankNode> {
        let token = node.first_token().unwrap();
        if token.kind() != Kind::Blank {
            return self.iri(node).map(Into::into);
        }
        if let Some(blank) = self.labels.get(token.text()) {
            return Ok(blank.clone().into());
        }
        let blank = self.fresh();
        self.labels.insert(token.text().into(), blank.clone());
        Ok(blank.into())
    }

    fn fact(&mut self, node: &Node, graph: &mut Graph) -> Result<()> {
        let mut children = node.children();
        let subject = self.resource(&children.next().unwrap())?;
        if node.children_with_tokens().any(|t| t.kind() == Kind::Colon) {
            for child in children {
                if child.kind() == Kind::Fields {
                    self.fields(&subject, &child, graph)?;
                } else {
                    graph.assert(
                        Triple::new(subject.clone(), rdf::TYPE, self.iri(&child)?),
                        &child,
                    );
                }
            }
        } else {
            let next = children.next().unwrap();
            if next.kind() == Kind::Fields {
                self.fields(&subject, &next, graph)?;
            } else {
                let predicate = self.iri(&next)?;
                let value = children.next().unwrap();
                let object = self.object(&value, graph)?;
                graph.assert(Triple::new(subject, predicate, object), &value);
            }
        }
        Ok(())
    }

    fn fields(
        &mut self,
        subject: &NamedOrBlankNode,
        fields: &Node,
        graph: &mut Graph,
    ) -> Result<()> {
        for field in fields.children() {
            let mut children = field.children();
            let predicate = self.iri(&children.next().unwrap())?;
            for value in children {
                let object = self.object(&value, graph)?;
                graph.assert(
                    Triple::new(subject.clone(), predicate.clone(), object),
                    &value,
                );
            }
        }
        Ok(())
    }

    fn object(&mut self, node: &Node, graph: &mut Graph) -> Result<Term> {
        match node.kind() {
            Kind::Anonymous => {
                let blank = self.fresh();
                self.fields(&blank.clone().into(), node, graph)?;
                Ok(blank.into())
            }
            Kind::Collection => {
                let mut items = node.children().peekable();
                if items.peek().is_none() {
                    return Ok(rdf::NIL.into());
                }
                let head = self.fresh();
                let mut cell = head.clone();
                while let Some(item) = items.next() {
                    let value = self.object(&item, graph)?;
                    graph.assert(Triple::new(cell.clone(), rdf::FIRST, value), &item);
                    if items.peek().is_some() {
                        let next = self.fresh();
                        graph.assert(Triple::new(cell, rdf::REST, next.clone()), &item);
                        cell = next;
                    } else {
                        graph.assert(Triple::new(cell, rdf::REST, rdf::NIL), &item);
                        break;
                    }
                }
                Ok(head.into())
            }
            _ => self.term(node),
        }
    }

    // The grammar restricts quoted objects to terms. No graph is available
    // here, even for a nested triple, so quotation cannot assert a fact.
    fn term(&mut self, node: &Node) -> Result<Term> {
        match node.kind() {
            Kind::Reference => self.resource(node).map(Into::into),
            Kind::Literal => literal(node, |n| self.iri(n)).map(Into::into),
            Kind::Triple => {
                let mut children = node.children();
                let subject = self.resource(&children.next().unwrap())?;
                let predicate = self.iri(&children.next().unwrap())?;
                let object = self.term(&children.next().unwrap())?;
                Ok(Triple::new(subject, predicate, object).into())
            }
            _ => unreachable!("checked RDF term"),
        }
    }
}

/// The RDF term that a literal stands for. `iri` expands the name of a datatype.
pub fn literal(node: &Node, iri: impl FnOnce(&Node) -> Result<NamedNode>) -> Result<Literal> {
    let first = node.first_token().unwrap();
    let text = first.text();
    match first.kind() {
        Kind::StringLit => {
            let value = string(&first, text)?;
            let Some(reference) = node.first_child() else {
                return Ok(Literal::new_simple_literal(value));
            };
            let datatype = iri(&reference)?;
            if datatype == rdf::LANG_STRING || datatype == rdf::DIR_LANG_STRING {
                return Err(Diagnostic {
                    code: "D003",
                    range: reference.text_range(),
                    message: "a language string requires a tag such as @en or @ar--rtl".into(),
                });
            }
            Ok(Literal::new_typed_literal(value, datatype))
        }
        Kind::Localized => {
            let (quoted, tag) = text.rsplit_once('@').unwrap();
            let value = string(&first, quoted)?;
            if let Some((language, direction)) = tag.split_once("--") {
                let direction = match direction {
                    "ltr" => BaseDirection::Ltr,
                    "rtl" => BaseDirection::Rtl,
                    _ => unreachable!("checked language direction"),
                };
                Literal::new_directional_language_tagged_literal(value, language, direction)
            } else {
                Literal::new_language_tagged_literal(value, tag)
            }
            .map_err(|e| Diagnostic {
                code: "D003",
                range: first.text_range(),
                message: format!("invalid language tag {tag:?} ({e})"),
            })
        }
        Kind::Bool => Ok(Literal::new_typed_literal(text, xsd::BOOLEAN)),
        Kind::Number | Kind::Plus | Kind::Minus => {
            let value = if first.kind() == Kind::Number {
                text.to_owned()
            } else {
                format!("{text}{}", node.last_token().unwrap().text())
            };
            let datatype = if value.contains(['e', 'E']) {
                xsd::DOUBLE
            } else if value.contains('.') {
                xsd::DECIMAL
            } else {
                xsd::INTEGER
            };
            Ok(Literal::new_typed_literal(value, datatype))
        }
        _ => Err(Diagnostic {
            code: "D002",
            range: first.text_range(),
            message: "bytes are not an RDF literal".into(),
        }),
    }
}

fn string(token: &Token, text: &str) -> Result<String> {
    serde_json::from_str(&ebo_syntax::normalize_string_continuations(text)).map_err(|e| {
        Diagnostic {
            code: "D002",
            range: token.text_range(),
            message: format!("invalid Unicode string ({e})"),
        }
    })
}
