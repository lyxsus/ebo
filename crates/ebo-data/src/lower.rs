use crate::{Dataset, Graph};
use ebo_core::{Iri, Vocabularies};
use ebo_syntax::{Diagnostic, Entry, Kind, Node, Parse, TextRange, Token};
use oxrdf::{
    BaseDirection, BlankNode, GraphName, Literal, NamedNode, NamedNodeRef, NamedOrBlankNode, Term,
    Triple,
    vocab::{rdf, rdfs, xsd},
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    sync::Arc,
};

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
    for node in root
        .children()
        .filter(|node| node.kind() == Kind::VocabularyImport)
    {
        loader.vocabularies.declare_import(&node)?;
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
            for import in scope
                .children()
                .filter(|node| node.kind() == Kind::VocabularyImport)
            {
                loader.vocabularies.declare_import(&import)?;
            }
            // A static extraction must not bypass name conflicts that the
            // normal program linker would reject in an inherited scope.
            for declaration in scope.children().filter(|node| {
                matches!(
                    node.kind(),
                    Kind::Definition | Kind::Destructure | Kind::Import
                )
            }) {
                for name in ebo_syntax::labels(&declaration) {
                    if loader.vocabularies.named_alias(name.text()).is_some() {
                        return Err(Diagnostic {
                            code: "R001",
                            range: name.text_range(),
                            message: format!(
                                "lexical binding {} conflicts with a named RDF import",
                                name.text()
                            ),
                        });
                    }
                }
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
            Kind::Namespace | Kind::VocabularyImport => (),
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
    dataset.blank_count = loader.blank_count.into();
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
        // The contextual ontology head is a direct Name token; ordinary
        // facts begin with a Reference child and cannot have one here.
        if let Some(head) = node
            .children_with_tokens()
            .find_map(|item| item.into_token().filter(|token| token.kind() == Kind::Name))
        {
            return self.ontology_fact(node, head.text(), graph, None);
        }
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

    fn ontology_fact(
        &mut self,
        node: &Node,
        head: &str,
        graph: &mut Graph,
        enclosing_class: Option<&NamedOrBlankNode>,
    ) -> Result<()> {
        const ONE_OF: NamedNodeRef<'_> =
            NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#oneOf");
        const ON_DATATYPE: NamedNodeRef<'_> =
            NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#onDatatype");
        const WITH_RESTRICTIONS: NamedNodeRef<'_> =
            NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#withRestrictions");
        let mut children = node.children().peekable();
        let subject_node = children.next().unwrap();
        let subject = self.resource(&subject_node)?;
        match head {
            "enum" => {
                let values = children.next().unwrap();
                let list = self.object(&values, graph)?;
                graph.assert(
                    Triple::new(subject.clone(), rdf::TYPE, rdfs::DATATYPE),
                    &subject_node,
                );
                graph.assert(Triple::new(subject, ONE_OF, list), &values);
            }
            "datatype" => {
                let base_node = children.next().unwrap();
                let base = self.iri(&base_node)?;
                let fields = children.next().unwrap();
                // Validate every facet before lowering the restriction list.
                // The sugar only asserts RDF: no pattern execution, class
                // membership, or datatype value-space reasoning is hidden here.
                let mut seen = HashSet::new();
                let mut facets = Vec::new();
                for field in fields.children() {
                    let mut parts = field.children();
                    let facet_node = parts.next().unwrap();
                    let facet = self.iri(&facet_node)?;
                    let value_node = parts.next().unwrap();
                    let value = literal(&value_node, |n| self.iri(n))?;
                    if !seen.insert(facet.clone()) {
                        return Err(ontology_error(&facet_node, "duplicate datatype facet"));
                    }
                    if !legal_facet(&base, &facet, &value) {
                        return Err(ontology_error(
                            &field,
                            "unsupported datatype facet or facet literal in ontology sugar",
                        ));
                    }
                    facets.push((field, facet, value, value_node));
                }
                graph.assert(
                    Triple::new(subject.clone(), rdf::TYPE, rdfs::DATATYPE),
                    &subject_node,
                );
                graph.assert(Triple::new(subject.clone(), ON_DATATYPE, base), &base_node);
                // Exactly one fresh restriction blank per facet, inside an
                // ordinary ordered RDF collection; source ranges match the
                // facet and its literal, just as explicit collection syntax.
                let list = self.fresh();
                let mut cell = list.clone();
                let count = facets.len();
                for (index, (field, facet, value, value_node)) in facets.into_iter().enumerate() {
                    let restriction = self.fresh();
                    graph.assert(Triple::new(restriction.clone(), facet, value), &value_node);
                    graph.assert(Triple::new(cell.clone(), rdf::FIRST, restriction), &field);
                    if index + 1 == count {
                        graph.assert(Triple::new(cell.clone(), rdf::REST, rdf::NIL), &field);
                    } else {
                        let next = self.fresh();
                        graph.assert(Triple::new(cell, rdf::REST, next.clone()), &field);
                        cell = next;
                    }
                }
                graph.assert(Triple::new(subject, WITH_RESTRICTIONS, list), &fields);
            }
            "class" | "property" => {
                const OWL_CLASS: NamedNodeRef<'_> =
                    NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#Class");
                // An explicit type list contributes exactly its named IRIs;
                // no implicit additional owl:Class or rdf:Property.
                let has_explicit_types = node
                    .children_with_tokens()
                    .any(|item| item.kind() == Kind::As);
                let header = node.children_with_tokens().find_map(|item| {
                    item.into_token()
                        .filter(|token| matches!(token.kind(), Kind::Colon | Kind::Arrow))
                });
                if has_explicit_types {
                    // Type references before the optional colon are distinct
                    // from parent/domain/range references after it.
                    while children.peek().is_some_and(|child| {
                        child.kind() == Kind::Reference
                            && header.as_ref().is_none_or(|colon| {
                                child.text_range().start() < colon.text_range().start()
                            })
                    }) {
                        let declared_type = children.next().unwrap();
                        graph.assert(
                            Triple::new(subject.clone(), rdf::TYPE, self.iri(&declared_type)?),
                            &declared_type,
                        );
                    }
                } else {
                    let default_type = if head == "class" {
                        OWL_CLASS
                    } else {
                        rdf::PROPERTY
                    };
                    graph.assert(
                        Triple::new(subject.clone(), rdf::TYPE, default_type),
                        &subject_node,
                    );
                }
                // The arrow separates explicit RDFS domains and ranges.
                // No arrow means no invented domain/range; ordinary fields
                // can assert schema:domainIncludes, one-sided ranges, etc.
                let arrow = node.children_with_tokens().find_map(|item| {
                    item.into_token()
                        .filter(|token| token.kind() == Kind::Arrow)
                });
                // A nested shorthand arrow contributes precisely the
                // enclosing class domain; no arrow means grouping only.
                if let (Some(domain), Some(operator)) = (enclosing_class, arrow.as_ref()) {
                    graph.assert(
                        Triple::new(subject.clone(), rdfs::DOMAIN, domain.clone()),
                        &subject_node,
                    );
                    debug_assert_eq!(operator.kind(), Kind::Arrow);
                }
                for child in children {
                    if child.kind() == Kind::Fields {
                        if head == "class" {
                            self.class_fields(&subject, &child, graph)?;
                        } else {
                            self.fields(&subject, &child, graph)?;
                        }
                    } else {
                        let predicate = if head == "class" {
                            rdfs::SUB_CLASS_OF
                        } else if child.text_range().start()
                            < arrow.as_ref().unwrap().text_range().start()
                        {
                            rdfs::DOMAIN
                        } else {
                            rdfs::RANGE
                        };
                        graph.assert(
                            Triple::new(subject.clone(), predicate, self.iri(&child)?),
                            &child,
                        );
                    }
                }
            }
            _ => unreachable!("checked ontology head"),
        }
        Ok(())
    }

    fn class_fields(
        &mut self,
        subject: &NamedOrBlankNode,
        fields: &Node,
        graph: &mut Graph,
    ) -> Result<()> {
        for field in fields.children() {
            if field.kind() == Kind::Fact {
                self.ontology_fact(&field, "property", graph, Some(subject))?;
            } else {
                self.field(subject, &field, graph)?;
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
            self.field(subject, &field, graph)?;
        }
        Ok(())
    }

    fn field(&mut self, subject: &NamedOrBlankNode, field: &Node, graph: &mut Graph) -> Result<()> {
        let mut children = field.children();
        let predicate = self.iri(&children.next().unwrap())?;
        for value in children {
            let object = self.object(&value, graph)?;
            graph.assert(
                Triple::new(subject.clone(), predicate.clone(), object),
                &value,
            );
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

fn ontology_error(node: &Node, message: &str) -> Diagnostic {
    Diagnostic {
        code: "D001",
        range: node.text_range(),
        message: message.into(),
    }
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn integer_lexical(value: &str) -> bool {
    digits(value.strip_prefix(['+', '-']).unwrap_or(value))
}

fn decimal_lexical(value: &str) -> bool {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    match unsigned.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(unsigned),
    }
}

// Narrow and explicit supported facets. Unknown bases and facets fail
// closed rather than synthesizing an unsupported OWL data range. Integer
// and decimal lexical checks do not parse into a bounded machine number.
fn legal_facet(base: &NamedNode, facet: &NamedNode, value: &Literal) -> bool {
    const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
    let Some(name) = facet.as_str().strip_prefix(XSD) else {
        return false;
    };
    if base.as_ref() == xsd::STRING {
        return match name {
            "pattern" => value.datatype() == xsd::STRING,
            "length" | "minLength" | "maxLength" => {
                value.datatype() == xsd::INTEGER
                    && digits(value.value().strip_prefix('+').unwrap_or(value.value()))
            }
            _ => false,
        };
    }
    if !matches!(
        name,
        "minInclusive" | "maxInclusive" | "minExclusive" | "maxExclusive"
    ) {
        return false;
    }
    if base.as_ref() == xsd::INTEGER {
        return value.datatype() == xsd::INTEGER && integer_lexical(value.value());
    }
    if base.as_ref() == xsd::DECIMAL {
        return (value.datatype() == xsd::INTEGER && integer_lexical(value.value()))
            || (value.datatype() == xsd::DECIMAL && decimal_lexical(value.value()));
    }
    false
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
