//! Reassemble the lossless rows produced by `rdf::graphEntries`.
use super::rdf_terms::{ByteBudget, check_depth, term_from_value};
use super::{Args, Engine, Env, Node, Result, Value};
use crate::{program::graph_program, view::Data};
use ebo_data::{Dataset, Graph};
use oxrdf::{GraphName, Quad, Term};
use std::{collections::HashSet, fmt::Write, rc::Rc};

const SOURCE: &str = "native RDF graph entries";
const OVERFLOW: EntryError = EntryError::Budget;

#[derive(Debug)]
enum EntryError {
    Invalid(String),
    Budget,
}

impl From<&str> for EntryError {
    fn from(text: &str) -> Self {
        Self::Invalid(text.into())
    }
}

struct Validated<'a> {
    graphs: Vec<(GraphName, &'a Graph)>,
    cost: usize,
}

fn validate(entries: &[Value]) -> std::result::Result<Validated<'_>, EntryError> {
    if entries.len() > graph_program::ITEMS {
        return Err(OVERFLOW);
    }
    let mut graphs = Vec::with_capacity(entries.len());
    let mut seen = HashSet::with_capacity(entries.len());
    let mut saw_default = false;
    let mut rows = 0usize;
    let mut bytes = ByteBudget(graph_program::TRANSFER_BYTES);
    let mut projected_bytes = ByteBudget(graph_program::TRANSFER_BYTES);

    for entry in entries {
        let Value::Record(fields) = entry else {
            return Err("each graph entry must be a record".into());
        };
        let kind = match fields.get("kind") {
            Some(Value::String(kind)) => kind.as_str(),
            _ => return Err("graph entry kind must be text".into()),
        };
        let name = match (kind, fields.get("name")) {
            ("default", Some(Value::Null)) => {
                if saw_default {
                    return Err("graph entries contain the default graph more than once".into());
                }
                saw_default = true;
                GraphName::DefaultGraph
            }
            ("iri", Some(value)) => match term_from_value(value) {
                Ok(Term::NamedNode(iri)) => GraphName::NamedNode(iri),
                _ => return Err("named graph entry requires an IRI name".into()),
            },
            ("blank", Some(value)) => match term_from_value(value) {
                Ok(Term::BlankNode(blank)) => GraphName::BlankNode(blank),
                _ => return Err("blank graph entry requires a blank-node name".into()),
            },
            ("default", _) => return Err("default graph entry name must be null".into()),
            ("iri" | "blank", None) => return Err("named graph entry is missing its name".into()),
            _ => return Err("unsupported graph entry kind".into()),
        };
        if !seen.insert(name.clone()) {
            return Err("graph entries contain a duplicate graph name".into());
        }
        let Some(Value::Graph(graph)) = fields.get("graph") else {
            return Err("graph entry must contain a Graph value".into());
        };
        if graph.dataset.named_graphs().len() != 0 {
            return Err("each graph entry must contain one selected graph".into());
        }
        let selected = graph.dataset.default_graph();
        rows = rows.checked_add(selected.triples().len()).ok_or(OVERFLOW)?;
        if rows > graph_program::ITEMS {
            return Err(OVERFLOW);
        }
        let label = match &name {
            GraphName::DefaultGraph => "DEFAULT".len(),
            GraphName::NamedNode(iri) => iri.as_str().len().checked_add(2).ok_or(OVERFLOW)?,
            GraphName::BlankNode(blank) => blank.as_str().len().checked_add(2).ok_or(OVERFLOW)?,
        };
        let label = label.checked_add(" graph ".len()).ok_or(OVERFLOW)?;
        // Check both input transfer and the labels a subsequent inventory
        // would produce from this dataset.
        let input = graph.source.len().checked_add(label).ok_or(OVERFLOW)?;
        bytes.0 = bytes.0.checked_sub(input).ok_or(OVERFLOW)?;
        projected_bytes.0 = projected_bytes
            .0
            .checked_sub(SOURCE.len().checked_add(label).ok_or(OVERFLOW)?)
            .ok_or(OVERFLOW)?;
        for triple in selected.triples() {
            check_depth(triple.object).map_err(EntryError::from)?;
            write!(bytes, "{triple}").map_err(|_| OVERFLOW)?;
        }
        graphs.push((name, selected));
    }
    if !saw_default {
        return Err("graph entries must include the default graph".into());
    }
    Ok(Validated {
        graphs,
        cost: entries.len().checked_add(rows).ok_or(OVERFLOW)?,
    })
}

impl Validated<'_> {
    fn assemble(self) -> Data {
        let names = self.graphs.iter().map(|(name, _)| name.clone());
        let quads = self.graphs.iter().flat_map(|(name, graph)| {
            graph.triples().map(move |triple| {
                let triple = triple.into_owned();
                Quad::new(
                    triple.subject,
                    triple.predicate,
                    triple.object,
                    name.clone(),
                )
            })
        });
        Data::new(SOURCE.into(), Dataset::from_quads(names, quads))
    }
}

impl Engine<'_> {
    /// Native implementation behind `rdf::fromGraphEntries(entries)`.
    pub(super) fn rdf_from_graph_entries(
        &mut self,
        env: &Env,
        node: &Node,
        args: &Args,
    ) -> Result<Value> {
        self.signature(env, node, args, 1, &[])?;
        let entries = self.eval(env, &args.positional[0])?;
        let Value::List(entries) = entries else {
            return Err(self.error(env, node, "D004", "fromGraphEntries requires a list"));
        };
        let checked = validate(&entries).map_err(|e| match e {
            EntryError::Invalid(message) => self.error(env, node, "D004", message),
            EntryError::Budget => self.error(
                env,
                node,
                "M009",
                "fromGraphEntries inventory budget exceeded",
            ),
        })?;
        self.graph_reserve(env, node, checked.cost)?;
        Ok(Value::Graph(Rc::new(checked.assemble())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ground, program::Fields};
    use oxrdf::{BlankNode, GraphName, NamedNode, Term, Triple};
    use std::sync::Arc;

    fn iri(s: &str) -> NamedNode {
        NamedNode::new(s).unwrap()
    }

    fn entry(kind: &str, name: Value, graph: Data) -> Value {
        Value::Record(Fields::few([
            ("kind", Value::String(kind.into())),
            ("name", name),
            ("graph", Value::Graph(Rc::new(graph))),
        ]))
    }

    #[test]
    fn round_trips_default_named_empty_and_blank_named_graphs() {
        let b = BlankNode::new("shared_scope_b").unwrap();
        let p = iri("urn:p");
        let default = Data::new(
            "d".into(),
            Dataset::from_triples([Triple::new(b.clone(), p.clone(), iri("urn:default"))]),
        );
        let named = GraphName::NamedNode(iri("urn:g"));
        let blank_name = GraphName::BlankNode(b.clone());
        let named_graph = Data::new(
            "n".into(),
            Dataset::from_triples([Triple::new(b.clone(), p.clone(), iri("urn:named"))]),
        );
        let empty_graph = Data::new("e".into(), Dataset::default());
        let blank_graph = Data::new(
            "b".into(),
            Dataset::from_triples([Triple::new(b.clone(), p, Term::BlankNode(b.clone()))]),
        );
        let entries = [
            entry("default", Value::Null, default),
            entry("iri", Value::Iri(Arc::new(iri("urn:g"))), named_graph),
            entry("iri", Value::Iri(Arc::new(iri("urn:empty"))), empty_graph),
            entry(
                "blank",
                Value::Term(Ground::from(Term::BlankNode(b.clone()))),
                blank_graph,
            ),
        ];
        let dataset = validate(&entries).unwrap().assemble().dataset;
        assert_eq!(dataset.graphs().len(), 4);
        assert_eq!(
            dataset
                .graph(&GraphName::NamedNode(iri("urn:empty")))
                .unwrap()
                .triples()
                .len(),
            0,
        );
        let target = dataset.graph(&named).unwrap().triples().next().unwrap();
        assert_eq!(
            target.subject.into_owned(),
            oxrdf::NamedOrBlankNode::BlankNode(b.clone())
        );
        assert_eq!(
            dataset
                .graph(&blank_name)
                .unwrap()
                .triples()
                .next()
                .unwrap()
                .object
                .into_owned(),
            Term::BlankNode(b)
        );
    }

    #[test]
    fn invalid_entry_refuses_the_whole_dataset() {
        let valid = entry(
            "default",
            Value::Null,
            Data::new("d".into(), Dataset::default()),
        );
        let invalid = Value::Record(Fields::few([("kind", Value::String("wat".into()))]));
        assert!(
            matches!(validate(&[valid, invalid]), Err(EntryError::Invalid(message)) if message == "unsupported graph entry kind")
        );
    }
    #[test]
    fn inventory_caps_headers_assertions_and_transfer_bytes() {
        let headers = vec![Value::Null; graph_program::ITEMS + 1];
        assert!(matches!(validate(&headers), Err(EntryError::Budget)));

        let triples = (0..=graph_program::ITEMS)
            .map(|i| Triple::new(iri(&format!("urn:s{i}")), iri("urn:p"), iri("urn:o")));
        let default = entry(
            "default",
            Value::Null,
            Data::new("d".into(), Dataset::from_triples(triples)),
        );
        assert!(matches!(validate(&[default]), Err(EntryError::Budget)));

        let large_literal =
            oxrdf::Literal::new_simple_literal("x".repeat(graph_program::TRANSFER_BYTES));
        let graph = Dataset::from_triples([Triple::new(iri("urn:s"), iri("urn:p"), large_literal)]);
        let default = entry("default", Value::Null, Data::new("d".into(), graph));
        assert!(matches!(validate(&[default]), Err(EntryError::Budget)));

        let default = entry(
            "default",
            Value::Null,
            Data::new(
                "x".repeat(graph_program::TRANSFER_BYTES),
                Dataset::default(),
            ),
        );
        assert!(matches!(validate(&[default]), Err(EntryError::Budget)));
    }
}
