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
use oxrdf::{GraphName, Literal, NamedNode, NamedOrBlankNode, Term, Triple, TripleRef};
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
        let mut explainer = Explainer::new(&mut graph);
        match value {
            Value::Derivation(run) => explainer.derivation(run),
            Value::Evidence(e) => {
                if !explainer.evidence(e, true) {
                    return Err("there is no proof to save".into());
                }
            }
            Value::Explanation {
                negative: false,
                rows,
                key,
            } => {
                let selection: Vec<_> = key.iter().cloned().map(Some).collect();
                answer(&mut explainer, rows, &selection)?;
            }
            Value::Explanations { rows, selection } => answer(&mut explainer, rows, selection)?,
            other => {
                return Err(format!(
                    "expected a derivation, its evidence or why over rows, got {}",
                    other.kind()
                ));
            }
        }
        let sources = std::mem::take(&mut explainer.sources);
        let derived = std::mem::take(&mut explainer.derived);
        Ok(Self::build(sources, derived, graph))
    }

    /// Name source files relative to this folder. A saved file is made to be
    /// shared, and snapshot labels would otherwise show local folder names.
    pub fn relative_to(mut self, folder: &str) -> Self {
        let Some(proofs) = self.dataset.graph(&self.proofs) else {
            return self;
        };
        let triples: Vec<_> = proofs
            .triples()
            .map(TripleRef::into_owned)
            .map(|mut t| {
                let label = t.predicate.as_str().strip_prefix("urn:ebo:logic:");
                if matches!(label, Some("snapshot" | "pattern" | "reason"))
                    && let Term::Literal(l) = &t.object
                {
                    t.object = Literal::new_simple_literal(l.value().replace(folder, "")).into();
                }
                t
            })
            .collect();
        let quads = self
            .dataset
            .graphs()
            .filter(|(name, _)| **name != self.proofs)
            .flat_map(|(name, g)| g.triples().map(|t| t.into_owned().in_graph(name.clone())))
            .chain(triples.into_iter().map(|t| t.in_graph(self.proofs.clone())));
        let names = self.dataset.graphs().map(|(name, _)| name.clone());
        self.dataset = Dataset::from_quads(names, quads);
        self
    }

    fn build(mut todo: Vec<Rc<Data>>, derived: Vec<[Term; 3]>, proofs: Graph) -> Self {
        // An input may hold the conclusions of an earlier rule program. Take
        // the facts it started from instead.
        let mut dataset = Dataset::default();
        let mut sources = 0;
        let mut next = 0;
        while let Some(data) = todo.get(next).cloned() {
            next += 1;
            let (stated, inputs) = data.stated();
            if let Some(stated) = stated {
                dataset = dataset.merge(&stated);
                sources += 1;
            }
            for input in inputs {
                if !todo.iter().any(|known| Rc::ptr_eq(known, &input)) {
                    todo.push(input);
                }
            }
        }
        let derived = derived.into_iter().filter_map(|[s, p, o]| {
            // RDF has no triple with a literal subject. Such an inferred fact
            // is still described in the proof graph.
            let s: NamedOrBlankNode = match s {
                Term::NamedNode(n) => n.into(),
                Term::BlankNode(b) => b.into(),
                _ => return None,
            };
            let Term::NamedNode(p) = p else { return None };
            Some(Triple::new(s, p, o))
        });
        let conclusions = unused(&dataset, CONCLUSIONS);
        let names = unused(&dataset, PROOFS);
        let added = Dataset::from_quads(
            [conclusions.clone(), names.clone()],
            derived.map(|t| t.in_graph(conclusions.clone())).chain(
                proofs
                    .into_triples()
                    .into_iter()
                    .map(|t| t.in_graph(names.clone())),
            ),
        );
        Self {
            dataset: dataset.merge(&added),
            conclusions,
            proofs: names,
            sources,
        }
    }
}

fn answer(explainer: &mut Explainer, rows: &Rows, selection: &Selection) -> Result<(), String> {
    match explainer.answer(rows, selection)? {
        0 => Err("no matching rows to save".into()),
        _ => Ok(()),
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
