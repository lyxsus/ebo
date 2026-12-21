use crate::{Dataset, Graph};
use oxrdf::{
    BaseDirection, BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, Term, Triple,
    vocab::{rdf, xsd},
};
use rdfx_core::Vocabularies;
use rdfx_syntax::{Diagnostic, Entry, Kind, Node, Parse, Token};
use std::{collections::HashMap, sync::Arc};

type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Default)]
struct Loader {
    vocabularies: Vocabularies,
    labels: HashMap<String, BlankNode>,
    blank_count: usize,
}

pub(super) fn lower(parsed: &Parse) -> Result<Dataset> {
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
    let mut dataset = Dataset::default();
    for node in root.children() {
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
        self.assertions
            .entry(triple)
            .or_default()
            .push(origin.text_range());
    }
}

impl Loader {
    fn iri(&self, node: &Node) -> Result<NamedNode> {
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
            Kind::Literal => self.literal(node).map(Into::into),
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

    fn literal(&self, node: &Node) -> Result<Literal> {
        let first = node.first_token().unwrap();
        let text = first.text();
        match first.kind() {
            Kind::StringLit => {
                let value = string(&first, text)?;
                let Some(reference) = node.first_child() else {
                    return Ok(Literal::new_simple_literal(value));
                };
                let datatype = self.iri(&reference)?;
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
            _ => unreachable!("checked literal"),
        }
    }
}

fn string(token: &Token, text: &str) -> Result<String> {
    serde_json::from_str(text).map_err(|e| Diagnostic {
        code: "D002",
        range: token.text_range(),
        message: format!("invalid Unicode string ({e})"),
    })
}
