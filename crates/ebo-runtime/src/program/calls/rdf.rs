//! Read-only RDF projections. Keep first-class graph and term values so the
//! same blank compares equal in headers, assertions and quoted children.
use super::{Engine, Env, Node, Result, Value};
use crate::{
    Ground,
    exact::Atom,
    program::{Fields, graph_program},
};
use oxrdf::{GraphName, Term};
use std::rc::Rc;

fn text(s: &str) -> Value {
    Value::String(s.into())
}

fn term(t: impl Into<Term>) -> Value {
    Value::from_atom(Atom::Term(t.into().into()))
}

impl Engine<'_> {
    pub(super) fn graph_entries(&mut self, env: &Env, node: &Node, value: Value) -> Result<Value> {
        let Value::Graph(data) = value else {
            return Err(self.error(env, node, "D004", "graphEntries requires a Graph"));
        };
        let headers = data.dataset.graphs().len();
        let overflow = |engine: &Self| {
            engine.error(env, node, "M009", "graphEntries inventory budget exceeded")
        };
        if headers > graph_program::ITEMS {
            return Err(overflow(self));
        }
        let rows = data.dataset.triple_count();
        if rows > graph_program::ITEMS {
            return Err(overflow(self));
        }
        self.graph_reserve(env, node, headers + rows)?;
        // select_graph retains the source label in every selected value.
        // Check that amplification before allocating even the first entry.
        let mut bytes = data.source.len().saturating_mul(headers);
        for (name, _) in data.dataset.graphs() {
            let label = match name {
                GraphName::DefaultGraph => "DEFAULT".len(),
                GraphName::NamedNode(iri) => iri.as_str().len() + 2,
                GraphName::BlankNode(blank) => blank.as_str().len() + 2,
            };
            bytes = bytes.saturating_add(" graph ".len() + label);
            if bytes > graph_program::TRANSFER_BYTES {
                return Err(overflow(self));
            }
        }
        let entries = data.dataset.graphs().map(|(name, _)| {
            let (kind, key) = match name {
                GraphName::DefaultGraph => ("default", Value::Null),
                GraphName::NamedNode(iri) => ("iri", term(iri.clone())),
                GraphName::BlankNode(blank) => ("blank", term(blank.clone())),
            };
            let graph = data.select_graph(name).expect("selected from this dataset");
            Value::Record(Fields::few([
                ("kind", text(kind)),
                ("name", key),
                ("graph", Value::Graph(Rc::new(graph))),
            ]))
        });
        Ok(Value::List(entries.collect()))
    }

    pub(super) fn term_components(
        &mut self,
        env: &Env,
        node: &Node,
        value: Value,
    ) -> Result<Value> {
        let ground = value
            .as_ground()
            .ok_or_else(|| self.error(env, node, "D004", "termComponents requires an RDF term"))?;
        let bytes = ground.text().len();
        if bytes > graph_program::MAX_BYTES {
            return Err(self.error(env, node, "M009", "termComponents byte budget exceeded"));
        }
        self.graph_reserve(env, node, bytes.div_ceil(64))?;
        // Non-IRI Ground values store the canonical RDF spelling. Decode with
        // the RDF 1.2 parser, including its nesting check, never as JSON.
        let parts = match &ground {
            Ground::Iri(iri) => {
                Fields::few([("kind", text("iri")), ("value", Value::Iri(iri.clone()))])
            }
            Ground::Other(raw) => match raw.parse::<Term>().map_err(|e| {
                self.error(env, node, "D004", format!("cannot decode RDF term: {e}"))
            })? {
                Term::BlankNode(_) => {
                    Fields::few([("kind", text("blank")), ("value", Value::Term(ground))])
                }
                Term::Literal(literal) => Fields::few([
                    ("kind", text("literal")),
                    ("lexical", text(literal.value())),
                    ("datatype", term(literal.datatype().into_owned())),
                    ("language", literal.language().map_or(Value::Null, text)),
                    (
                        "direction",
                        literal
                            .direction()
                            .map_or(Value::Null, |d| text(&d.to_string())),
                    ),
                ]),
                Term::Triple(triple) => Fields::few([
                    ("kind", text("triple")),
                    ("subject", term(triple.subject)),
                    ("predicate", term(triple.predicate)),
                    ("object", term(triple.object)),
                ]),
                Term::NamedNode(iri) => Fields::few([("kind", text("iri")), ("value", term(iri))]),
            },
        };
        Ok(Value::Record(parts))
    }
}

#[test]
fn inventory_rejects_oversized_datasets_before_selection() {
    use crate::{program::Env, view::Data};
    use ebo_data::Dataset;
    use ebo_modules::{Program, Source};
    use oxrdf::{NamedNode, Triple};

    let program = Program::link(Source::new("main", "g = 1."), |_, _| panic!()).unwrap();
    let mut deny = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut deny);
    let node = program.module(0).parse.root();
    let id = |i| NamedNode::new(format!("urn:entry:{i}")).unwrap();
    let names = (0..graph_program::ITEMS).map(|i| GraphName::NamedNode(id(i)));
    let facts = (0..=graph_program::ITEMS).map(|i| Triple::new(id(i), id(0), id(1)));
    for dataset in [Dataset::from_quads(names, []), Dataset::from_triples(facts)] {
        let graph = Value::Graph(Rc::new(Data::new("g".into(), dataset)));
        let err = engine
            .graph_entries(&Env::default(), &node, graph)
            .err()
            .unwrap();
        assert_eq!(err.code, "M009");
    }
}
