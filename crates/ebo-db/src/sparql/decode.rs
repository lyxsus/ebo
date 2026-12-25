//! The answer of `sparql.ebo` as types. Its IRIs are resolved here.
use super::{
    GraphTarget, GraphUpdateOperation, Parsed, Query, QueryDataset, Update,
    term::{
        GraphName, GraphNamePattern, GroundQuad, GroundQuadPattern, GroundTerm, GroundTermPattern,
        GroundTriple, GroundTriplePattern, NamedNodePattern, Quad, QuadPattern, TermPattern,
        TriplePattern,
    },
};
use ebo_runtime::program::Value;
use oxiri::Iri;
use oxrdf::{
    BaseDirection, BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Variable,
    vocab::{rdf, xsd},
};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, String>;

fn bad() -> String {
    "the SPARQL parser returned an unexpected value".into()
}
fn list(v: &Value) -> R<&[Value]> {
    match v {
        Value::List(items) => Ok(items),
        _ => Err(bad()),
    }
}
fn word(v: &Value) -> R<&str> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err(bad()),
    }
}
fn number(v: &Value) -> R<i64> {
    match v {
        Value::Integer(n) => Ok(*n),
        _ => Err(bad()),
    }
}
fn flag(v: &Value) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(bad()),
    }
}
fn at(items: &[Value], i: usize) -> R<&Value> {
    items.get(i).ok_or_else(bad)
}
fn field<'a>(v: &'a Value, name: &str) -> R<&'a Value> {
    match v {
        Value::Record(fields) => fields.get(name).ok_or_else(bad),
        _ => Err(bad()),
    }
}
/// A node: its kind and the whole list.
fn node(v: &Value) -> R<(&str, &[Value])> {
    let items = list(v)?;
    Ok((word(at(items, 0)?)?, items))
}

pub struct Decoder<'a> {
    body: &'a Value,
    base: Option<Iri<String>>,
    /// The bases that the text declares.
    bases: Vec<Iri<String>>,
    prefixes: Vec<String>,
    blanks: HashMap<String, BlankNode>,
}

impl<'a> Decoder<'a> {
    pub fn new(answer: &'a Value, text: &str, base: Option<Iri<String>>) -> R<Self> {
        if !flag(field(answer, "ok")?)? {
            let found = usize::try_from(number(field(answer, "at")?)?).map_err(|_| bad())?;
            let before: String = text.chars().take(found).collect();
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            let message = word(field(answer, "message")?)?;
            return Err(format!("error at {line}:{column}: {message}"));
        }
        let mut decoder = Self {
            body: field(answer, "body")?,
            base,
            bases: vec![],
            prefixes: vec![],
            blanks: HashMap::new(),
        };
        for declared in list(field(answer, "bases")?)? {
            let declared = list(declared)?;
            let iri = decoder.resolve(word(at(declared, 0)?)?, number(at(declared, 1)?)?)?;
            decoder.bases.push(iri);
        }
        for declared in list(field(answer, "prefixes")?)? {
            let declared = list(declared)?;
            let iri = decoder.resolve(word(at(declared, 0)?)?, number(at(declared, 1)?)?)?;
            decoder.prefixes.push(iri.into_inner());
        }
        Ok(decoder)
    }

    /// The base that holds after the declaration of this number.
    fn base(&self, index: i64) -> Option<&Iri<String>> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.bases.get(i))
            .or(self.base.as_ref())
    }

    /// An IRI written between angle brackets.
    fn resolve(&self, text: &str, base: i64) -> R<Iri<String>> {
        match self.base(base) {
            Some(base) => base.resolve(text),
            None => Iri::parse(text.to_owned()),
        }
        .map_err(|e| format!("IRI parsing failed: {e}"))
    }

    fn iri(&self, v: &Value) -> R<NamedNode> {
        let (kind, items) = node(v)?;
        match kind {
            "I" => {
                let iri = self.resolve(word(at(items, 1)?)?, number(at(items, 2)?)?)?;
                Ok(NamedNode::new_unchecked(iri.into_inner()))
            }
            "P" => {
                let prefix = usize::try_from(number(at(items, 1)?)?).map_err(|_| bad())?;
                let mut iri = self.prefixes.get(prefix).ok_or_else(bad)?.clone();
                iri.push_str(word(at(items, 2)?)?);
                let iri = Iri::parse(iri).map_err(|e| format!("IRI parsing failed: {e}"))?;
                Ok(NamedNode::new_unchecked(iri.into_inner()))
            }
            "R" => Ok(match word(at(items, 1)?)? {
                "type" => rdf::TYPE,
                "first" => rdf::FIRST,
                "rest" => rdf::REST,
                "nil" => rdf::NIL,
                "reifies" => rdf::REIFIES,
                _ => return Err(bad()),
            }
            .into_owned()),
            _ => Err("expected an IRI".into()),
        }
    }

    fn variable(v: &Value) -> R<Variable> {
        let (kind, items) = node(v)?;
        match kind {
            "V" => Ok(Variable::new_unchecked(word(at(items, 1)?)?)),
            _ => Err(bad()),
        }
    }

    fn literal(&self, v: &Value) -> R<Literal> {
        let (kind, items) = node(v)?;
        let raw = word(at(items, 1)?)?;
        Ok(match kind {
            "S" => Literal::new_simple_literal(raw),
            "L" => {
                let value = raw;
                let tag = word(at(items, 2)?)?.trim_start_matches('@');
                let (language, direction) = match tag.split_once("--") {
                    Some((language, direction)) => (language, Some(direction)),
                    None => (tag, None),
                };
                let language = language.to_ascii_lowercase();
                let literal = match direction {
                    None => Literal::new_language_tagged_literal(value, language),
                    Some(direction) => {
                        let direction = match direction {
                            "ltr" => BaseDirection::Ltr,
                            "rtl" => BaseDirection::Rtl,
                            _ => {
                                return Err(
                                    "the only base directions allowed are 'rtl' and 'ltr'".into()
                                );
                            }
                        };
                        Literal::new_directional_language_tagged_literal(value, language, direction)
                    }
                };
                literal.map_err(|_| "language tag parsing failed")?
            }
            "D" => Literal::new_typed_literal(raw, self.iri(at(items, 2)?)?),
            "N" => {
                let datatype = match word(at(items, 2)?)? {
                    "integer" => xsd::INTEGER,
                    "decimal" => xsd::DECIMAL,
                    "double" => xsd::DOUBLE,
                    "boolean" => xsd::BOOLEAN,
                    _ => return Err(bad()),
                };
                Literal::new_typed_literal(raw, datatype)
            }
            _ => return Err(bad()),
        })
    }

    fn blank(&mut self, kind: &str, key: &Value) -> R<BlankNode> {
        Ok(match (kind, key) {
            ("B", Value::String(label)) => BlankNode::new_unchecked(label.to_string()),
            ("A", Value::String(key)) => self.blanks.entry(key.to_string()).or_default().clone(),
            ("A", Value::Integer(key)) => self.blanks.entry(key.to_string()).or_default().clone(),
            _ => return Err(bad()),
        })
    }

    fn term(&mut self, v: &Value) -> R<TermPattern> {
        let (kind, items) = node(v)?;
        Ok(match kind {
            "V" => TermPattern::Variable(Self::variable(v)?),
            "I" | "P" | "R" => TermPattern::NamedNode(self.iri(v)?),
            "B" | "A" => TermPattern::BlankNode(self.blank(kind, at(items, 1)?)?),
            "T" => TermPattern::Triple(Box::new(TriplePattern {
                subject: self.term(at(items, 1)?)?,
                predicate: self.predicate(at(items, 2)?)?,
                object: self.term(at(items, 3)?)?,
            })),
            _ => TermPattern::Literal(self.literal(v)?),
        })
    }

    fn predicate(&self, v: &Value) -> R<NamedNodePattern> {
        Ok(match node(v)?.0 {
            "V" => NamedNodePattern::Variable(Self::variable(v)?),
            _ => NamedNodePattern::NamedNode(self.iri(v)?),
        })
    }

    /// A triple written as `[s, p, o]`.
    fn triple(&mut self, v: &Value) -> R<TriplePattern> {
        let items = list(v)?;
        Ok(TriplePattern {
            subject: self.term(at(items, 0)?)?,
            predicate: self.predicate(at(items, 1)?)?,
            object: self.term(at(items, 2)?)?,
        })
    }

    fn triples(&mut self, v: &Value) -> R<Vec<TriplePattern>> {
        list(v)?.iter().map(|t| self.triple(t)).collect()
    }

    fn dataset(&self, v: &Value) -> R<Option<QueryDataset>> {
        let all = |v| list(v)?.iter().map(|g| self.iri(g)).collect::<R<Vec<_>>>();
        Ok(match list(v)? {
            [] => None,
            [default] => Some(QueryDataset {
                default: all(default)?,
                named: None,
            }),
            [default, named] => Some(QueryDataset {
                default: all(default)?,
                named: Some(all(named)?),
            }),
            _ => return Err(bad()),
        })
    }

    pub fn query(mut self) -> R<Query> {
        let (form, items) = node(self.body)?;
        let dataset = self.dataset(at(items, 1)?)?;
        let tree = self.checked(at(items, 2)?)?;
        let template = match form {
            "Construct" => self.triples(at(items, 3)?)?,
            _ => vec![],
        };
        let base_iri = self.bases.pop().or(self.base);
        Ok(match form {
            "Select" => Query::Select {
                dataset,
                tree,
                base_iri,
            },
            "Ask" => Query::Ask {
                dataset,
                tree,
                base_iri,
            },
            "Describe" => Query::Describe {
                dataset,
                tree,
                base_iri,
            },
            "Construct" => Query::Construct {
                template,
                dataset,
                tree,
                base_iri,
            },
            _ => return Err(bad()),
        })
    }

    /// The tree as `plan.ebo` reads it, with each IRI and prefixed name as
    /// `["I", iri]`, after refusing what a pattern cannot say.
    fn checked(&mut self, v: &Value) -> R<Parsed> {
        Ok(match v {
            Value::String(s) => Parsed::Text(s.to_string()),
            Value::Integer(n) => Parsed::Number(*n),
            Value::Bool(b) => Parsed::Flag(*b),
            _ => {
                let items = list(v)?;
                match items {
                    [Value::String(kind), ..] => match &**kind {
                        "I" | "P" => {
                            return Ok(Parsed::List(vec![
                                Parsed::Text("I".into()),
                                Parsed::Text(self.iri(v)?.into_string()),
                            ]));
                        }
                        "L" => {
                            self.literal(v)?;
                        }
                        "Agg" => return Err("Unexpected aggregate".into()),
                        "Slice" => {
                            for (i, what) in [(2, "offset"), (3, "limit")] {
                                if let Some(n) = list(at(items, i)?)?.first()
                                    && word(n)?.parse::<usize>().is_err()
                                {
                                    return Err(format!(
                                        "the query {what} should be a non negative integer"
                                    ));
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
                Parsed::List(items.iter().map(|x| self.checked(x)).collect::<R<_>>()?)
            }
        })
    }

    /// A quad written as `[s, p, o, graph]`, where `[]` is the default graph.
    fn quad(&mut self, v: &Value) -> R<QuadPattern> {
        let items = list(v)?;
        let graph = at(items, 3)?;
        Ok(QuadPattern {
            subject: self.term(at(items, 0)?)?,
            predicate: self.predicate(at(items, 1)?)?,
            object: self.term(at(items, 2)?)?,
            graph_name: match list(graph)? {
                [] => GraphNamePattern::DefaultGraph,
                _ => match self.predicate(graph)? {
                    NamedNodePattern::NamedNode(n) => GraphNamePattern::NamedNode(n),
                    NamedNodePattern::Variable(v) => GraphNamePattern::Variable(v),
                },
            },
        })
    }

    fn quads(&mut self, v: &Value) -> R<Vec<QuadPattern>> {
        list(v)?.iter().map(|q| self.quad(q)).collect()
    }

    fn graph_name(&self, v: &Value) -> R<GraphName> {
        Ok(match list(v)? {
            [] => GraphName::DefaultGraph,
            [iri] => GraphName::NamedNode(self.iri(iri)?),
            _ => return Err(bad()),
        })
    }

    pub fn update(mut self) -> R<Update> {
        let mut operations = vec![];
        // Blank node labels of the INSERT DATA operations before this one.
        let mut used = HashSet::new();
        for operation in list(self.body)? {
            self.operation(operation, &mut operations)?;
            if let Some(GraphUpdateOperation::InsertData { data }) = operations.last()
                && node(operation)?.0 == "InsertData"
            {
                let mut found = vec![];
                for quad in data {
                    if let NamedOrBlankNode::BlankNode(b) = &quad.subject {
                        found.push(b.clone());
                    }
                    blanks(&quad.object, &mut found);
                }
                if let Some(shared) = found.iter().find(|b| used.contains(*b)) {
                    return Err(format!(
                        "The blank node {shared} cannot be shared by multiple blocks"
                    ));
                }
                used.extend(found);
            }
        }
        Ok(Update {
            base_iri: self.bases.pop().or(self.base),
            operations,
        })
    }

    fn operation(&mut self, v: &Value, out: &mut Vec<GraphUpdateOperation>) -> R<()> {
        use GraphUpdateOperation as U;
        let (kind, items) = node(v)?;
        let item = |i| at(items, i);
        match kind {
            "InsertData" => out.push(U::InsertData {
                data: self
                    .quads(item(1)?)?
                    .into_iter()
                    .map(inserted)
                    .collect::<R<_>>()?,
            }),
            "DeleteData" => out.push(U::DeleteData {
                data: self
                    .quads(item(1)?)?
                    .into_iter()
                    .map(|q| deleted(inserted(q)?))
                    .collect::<R<_>>()?,
            }),
            "DeleteWhere" => out.push(U::DeleteInsert {
                delete: self.deletions(item(1)?)?,
                insert: vec![],
                using: None,
                tree: self.checked(item(2)?)?,
            }),
            "Modify" => out.push(U::DeleteInsert {
                delete: self.deletions(item(1)?)?,
                insert: self.quads(item(2)?)?,
                using: self.dataset(item(3)?)?,
                tree: self.checked(item(4)?)?,
            }),
            "Load" => out.push(U::Load {
                silent: flag(item(1)?)?,
                source: self.iri(item(2)?)?,
                destination: self.graph_name(item(3)?)?,
            }),
            "CLEAR" | "DROP" => {
                let silent = flag(item(1)?)?;
                let graph = match node(item(2)?)?.0 {
                    "DEFAULT" => GraphTarget::DefaultGraph,
                    "NAMED" => GraphTarget::NamedGraphs,
                    "ALL" => GraphTarget::AllGraphs,
                    _ => GraphTarget::NamedNode(self.iri(item(2)?)?),
                };
                out.push(if kind == "CLEAR" {
                    U::Clear { silent, graph }
                } else {
                    U::Drop { silent, graph }
                });
            }
            "CREATE" => out.push(U::Create {
                silent: flag(item(1)?)?,
                graph: self.iri(item(2)?)?,
            }),
            // As SPARQL 1.1 Update rewrites them.
            "ADD" | "MOVE" | "COPY" => {
                let silent = flag(item(1)?)?;
                let source = self.graph_name(item(2)?)?;
                let to = self.graph_name(item(3)?)?;
                if source == to {
                    return Ok(());
                }
                if kind != "ADD" {
                    out.push(U::Drop {
                        silent: true,
                        graph: target(to.clone()),
                    });
                }
                out.push(copy(source.clone(), to));
                if kind == "MOVE" {
                    out.push(U::Drop {
                        silent,
                        graph: target(source),
                    });
                }
            }
            _ => return Err(bad()),
        }
        Ok(())
    }

    fn deletions(&mut self, v: &Value) -> R<Vec<GroundQuadPattern>> {
        self.quads(v)?.into_iter().map(deletion).collect()
    }
}

fn subject(term: TermPattern) -> R<NamedOrBlankNode> {
    match term {
        TermPattern::NamedNode(n) => Ok(n.into()),
        TermPattern::BlankNode(b) => Ok(b.into()),
        _ => Err("Variables are not allowed in INSERT DATA".into()),
    }
}

fn object(term: TermPattern) -> R<Term> {
    Ok(match term {
        TermPattern::NamedNode(n) => n.into(),
        TermPattern::BlankNode(b) => b.into(),
        TermPattern::Literal(l) => l.into(),
        TermPattern::Triple(t) => {
            let NamedNodePattern::NamedNode(predicate) = t.predicate else {
                return Err("Variables are not allowed in INSERT DATA".into());
            };
            oxrdf::Triple::new(subject(t.subject)?, predicate, object(t.object)?).into()
        }
        TermPattern::Variable(_) => return Err("Variables are not allowed in INSERT DATA".into()),
    })
}

fn inserted(q: QuadPattern) -> R<Quad> {
    let (NamedNodePattern::NamedNode(predicate), graph) = (q.predicate, q.graph_name) else {
        return Err("Variables are not allowed in INSERT DATA".into());
    };
    Ok(Quad {
        subject: subject(q.subject)?,
        predicate,
        object: object(q.object)?,
        graph_name: match graph {
            GraphNamePattern::NamedNode(n) => GraphName::NamedNode(n),
            GraphNamePattern::DefaultGraph => GraphName::DefaultGraph,
            GraphNamePattern::Variable(_) => {
                return Err("Variables are not allowed in INSERT DATA".into());
            }
        },
    })
}

fn deleted(q: Quad) -> R<GroundQuad> {
    let blank = || String::from("Variables and blank nodes are not allowed in DELETE DATA");
    fn ground(term: Term) -> Option<GroundTerm> {
        Some(match term {
            Term::NamedNode(n) => GroundTerm::NamedNode(n),
            Term::Literal(l) => GroundTerm::Literal(l),
            Term::BlankNode(_) => return None,
            Term::Triple(t) => {
                let NamedOrBlankNode::NamedNode(subject) = t.subject else {
                    return None;
                };
                GroundTerm::Triple(Box::new(GroundTriple {
                    subject,
                    predicate: t.predicate,
                    object: ground(t.object)?,
                }))
            }
        })
    }
    let NamedOrBlankNode::NamedNode(subject) = q.subject else {
        return Err(blank());
    };
    Ok(GroundQuad {
        subject,
        predicate: q.predicate,
        object: ground(q.object).ok_or_else(blank)?,
        graph_name: q.graph_name,
    })
}

fn pattern_term(term: TermPattern) -> R<GroundTermPattern> {
    Ok(match term {
        TermPattern::NamedNode(n) => GroundTermPattern::NamedNode(n),
        TermPattern::Literal(l) => GroundTermPattern::Literal(l),
        TermPattern::Variable(v) => GroundTermPattern::Variable(v),
        TermPattern::Triple(t) => GroundTermPattern::Triple(Box::new(GroundTriplePattern {
            subject: pattern_term(t.subject)?,
            predicate: t.predicate,
            object: pattern_term(t.object)?,
        })),
        TermPattern::BlankNode(_) => {
            return Err("Blank nodes are not allowed in DELETE WHERE".into());
        }
    })
}

fn deletion(q: QuadPattern) -> R<GroundQuadPattern> {
    Ok(GroundQuadPattern {
        subject: pattern_term(q.subject)?,
        predicate: q.predicate,
        object: pattern_term(q.object)?,
        graph_name: q.graph_name,
    })
}

fn blanks(term: &Term, found: &mut Vec<BlankNode>) {
    match term {
        Term::BlankNode(b) => found.push(b.clone()),
        Term::Triple(t) => {
            if let NamedOrBlankNode::BlankNode(b) = &t.subject {
                found.push(b.clone());
            }
            blanks(&t.object, found);
        }
        _ => {}
    }
}

fn target(graph: GraphName) -> GraphTarget {
    match graph {
        GraphName::NamedNode(n) => GraphTarget::NamedNode(n),
        GraphName::DefaultGraph => GraphTarget::DefaultGraph,
    }
}

/// Insert every triple of one graph into another.
fn copy(source: GraphName, to: GraphName) -> GraphUpdateOperation {
    let [s, p, o] = ["s", "p", "o"].map(Variable::new_unchecked);
    GraphUpdateOperation::DeleteInsert {
        delete: vec![],
        insert: vec![QuadPattern {
            subject: TermPattern::Variable(s),
            predicate: NamedNodePattern::Variable(p),
            object: TermPattern::Variable(o),
            graph_name: match to {
                GraphName::NamedNode(n) => GraphNamePattern::NamedNode(n),
                GraphName::DefaultGraph => GraphNamePattern::DefaultGraph,
            },
        }],
        using: None,
        tree: Parsed::all(match &source {
            GraphName::NamedNode(name) => Some(name.as_str()),
            GraphName::DefaultGraph => None,
        }),
    }
}
