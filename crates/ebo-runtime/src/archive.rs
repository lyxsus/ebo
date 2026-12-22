//! One dataset with source facts, conclusions and proofs. The source graphs
//! are copied unchanged. Conclusions and proofs get their own named graphs,
//! so a rule program can read the default graph of a saved file again.
use crate::{
    algebra::{Rows, Selection},
    logic::{Explainer, Graph},
    program::Value,
    view::Data,
};
use ebo_data::Dataset;
use oxrdf::{GraphName, NamedNode, NamedOrBlankNode, Term, Triple};
use std::rc::Rc;

pub const CONCLUSIONS: &str = "urn:ebo:logic:conclusions";
pub const PROOFS: &str = "urn:ebo:logic:proofs";

pub struct Archive {
    pub dataset: Dataset,
    pub conclusions: GraphName,
    pub proofs: GraphName,
    /// Number of source datasets merged into the file.
    pub sources: usize,
}

impl Archive {
    /// Collect a derivation, one of its proofs, or a `why` answer over rows.
    pub fn new(value: &Value) -> Result<Self, String> {
        let mut graph = Graph::default();
        let iris = |rows: &mut dyn Iterator<Item = crate::logic::Row>| {
            rows.map(|[s, p, o]| Triple::new((*s).clone(), (*p).clone(), (*o).clone()))
                .collect::<Vec<_>>()
        };
        match value {
            Value::Derivation(run) => {
                graph.derivation(run);
                let derived = iris(&mut run.derived());
                Self::build(&[run.data().clone()], derived, graph)
            }
            Value::Evidence(e) => {
                let derived = e.derived().ok_or("there is no proof to save")?;
                graph.evidence(e, true);
                let derived = iris(&mut derived.into_iter());
                Self::build(&[e.data().clone()], derived, graph)
            }
            Value::Explanation {
                negative: false,
                rows,
                key,
            } => {
                let selection: Vec<_> = key.iter().cloned().map(Some).collect();
                Self::answer(rows, &selection, graph)
            }
            Value::Explanations { rows, selection } => Self::answer(rows, selection, graph),
            other => Err(format!(
                "expected a derivation, its evidence or why over rows, got {}",
                other.kind()
            )),
        }
    }

    fn answer(rows: &Rows, selection: &Selection, mut graph: Graph) -> Result<Self, String> {
        let mut explainer = Explainer::new(&mut graph);
        if explainer.answer(rows, selection)? == 0 {
            return Err("no matching rows to save".into());
        }
        let sources = std::mem::take(&mut explainer.sources);
        let derived = std::mem::take(&mut explainer.derived)
            .into_iter()
            .filter_map(|[s, p, o]| {
                // RDF has no triple with a literal subject. Such an inferred
                // fact is still described in the proof graph.
                let s: NamedOrBlankNode = match s {
                    Term::NamedNode(n) => n.into(),
                    Term::BlankNode(b) => b.into(),
                    _ => return None,
                };
                let Term::NamedNode(p) = p else { return None };
                Some(Triple::new(s, p, o))
            })
            .collect();
        Self::build(&sources, derived, graph)
    }

    fn build(sources: &[Rc<Data>], derived: Vec<Triple>, proofs: Graph) -> Result<Self, String> {
        let mut dataset = Dataset::default();
        for data in sources {
            dataset = dataset.merge(&data.dataset);
        }
        let conclusions = unused(&dataset, CONCLUSIONS);
        let names = unused(&dataset, PROOFS);
        let added = Dataset::from_quads(
            [conclusions.clone(), names.clone()],
            derived
                .into_iter()
                .map(|t| t.in_graph(conclusions.clone()))
                .chain(
                    proofs
                        .into_triples()
                        .into_iter()
                        .map(|t| t.in_graph(names.clone())),
                ),
        );
        Ok(Self {
            dataset: dataset.merge(&added),
            conclusions,
            proofs: names,
            sources: sources.len(),
        })
    }
}

/// A source that was itself saved keeps its earlier graphs unchanged.
fn unused(data: &Dataset, base: &str) -> GraphName {
    let name = |s: String| GraphName::NamedNode(NamedNode::new_unchecked(s));
    std::iter::once(name(base.into()))
        .chain((2..).map(|i| name(format!("{base}:{i}"))))
        .find(|g| data.graph(g).is_none())
        .unwrap()
}
