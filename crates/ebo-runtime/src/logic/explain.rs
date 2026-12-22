//! Inert descriptions of query answers. Each fact and each shared witness
//! step gets one node, however many rows or witnesses refer to it.
use super::{
    Result,
    reflect::{Graph, literal},
};
use crate::{
    Ground,
    algebra::{Proof, Rows, Selection, Step},
    reason::{Basis, Trace},
    types::Check,
    view::Data,
};
use oxrdf::{BlankNode, Literal, Term};
use std::{collections::HashMap, rc::Rc, str::FromStr};

fn term(g: &Ground) -> Result<Term> {
    match g {
        Ground::Iri(i) => Ok((**i).clone().into()),
        Ground::Other(s) => Term::from_str(s).map_err(|e| format!("cannot reflect {s} ({e})")),
    }
}

/// Describe every selected row of an answer with all of its witnesses.
pub fn explain(rows: &Rows, selection: &Selection) -> Result<Data> {
    let mut graph = Graph::default();
    Explainer::new(&mut graph).answer(rows, selection)?;
    Ok(graph.finish())
}

pub(crate) struct Explainer<'g> {
    graph: &'g mut Graph,
    facts: HashMap<(*const (), usize), BlankNode>,
    steps: HashMap<*const Step, BlankNode>,
    /// Datasets that supplied a fact, in order of first use.
    pub sources: Vec<Rc<Data>>,
    /// Facts that inference added to a snapshot.
    pub derived: Vec<[Term; 3]>,
}

impl<'g> Explainer<'g> {
    pub fn new(graph: &'g mut Graph) -> Self {
        Self {
            graph,
            facts: HashMap::new(),
            steps: HashMap::new(),
            sources: Vec::new(),
            derived: Vec::new(),
        }
    }

    /// Return the number of proved rows. A fully named key without a match
    /// still gets a node, with an unknown status and no witness.
    pub fn answer(&mut self, rows: &Rows, selection: &Selection) -> Result<usize> {
        let mut count = 0;
        for (key, proofs) in rows.matching(selection) {
            count += 1;
            let root = self.row(rows, key, "Proved")?;
            self.witnesses(&root, proofs)?;
        }
        if count == 0
            && let Some(key) = selection.iter().cloned().collect::<Option<Vec<_>>>()
        {
            self.row(rows, &key, "Unknown")?;
        }
        Ok(count)
    }

    fn row(&mut self, rows: &Rows, key: &[Ground], status: &str) -> Result<BlankNode> {
        let root = self.graph.node("Explanation");
        self.graph.symbol(&root, "status", status);
        for (name, value) in rows.columns.iter().zip(key) {
            self.binding(&root, name, value)?;
        }
        Ok(root)
    }

    fn binding(&mut self, owner: &BlankNode, name: &str, value: &Ground) -> Result<()> {
        let node = BlankNode::default();
        self.graph.push(owner, "binding", node.clone());
        self.graph.push(&node, "name", literal(name));
        self.graph.push(&node, "value", term(value)?);
        Ok(())
    }

    fn witnesses(&mut self, owner: &BlankNode, proofs: &[Proof]) -> Result<()> {
        for proof in proofs {
            let node = self.graph.node("Witness");
            self.graph.push(owner, "witness", node.clone());
            for (i, step) in proof.iter().enumerate() {
                let step = self.step(step)?;
                self.graph.indexed(&node, "step", i, step);
            }
        }
        Ok(())
    }

    fn step(&mut self, step: &Rc<Step>) -> Result<BlankNode> {
        let id = Rc::as_ptr(step);
        if let Some(node) = self.steps.get(&id) {
            return Ok(node.clone());
        }
        let node = match step.as_ref() {
            Step::Body {
                snapshot,
                terms,
                derivations,
                checks,
                ..
            } => {
                let node = self.graph.node("Match");
                self.graph.push(&node, "snapshot", literal(snapshot));
                for (name, value) in terms {
                    self.binding(&node, name, value)?;
                }
                for (i, root) in self.traces(derivations)?.into_iter().enumerate() {
                    self.graph.indexed(&node, "premise", i, root);
                }
                for check in checks {
                    self.check(&node, check)?;
                }
                node
            }
            Step::Group {
                column,
                required,
                groups,
            } => {
                let node = self.graph.node("Count");
                self.graph.push(&node, "column", literal(column));
                self.graph
                    .push(&node, "required", Literal::from(*required as i64));
                for (value, proofs) in groups {
                    let group = BlankNode::default();
                    self.graph.push(&node, "group", group.clone());
                    self.graph.push(&group, "value", term(value)?);
                    self.witnesses(&group, proofs)?;
                }
                node
            }
            Step::Absent { pattern, complete } => {
                let node = self.graph.node("Absence");
                self.graph.push(&node, "pattern", literal(pattern));
                for predicate in complete {
                    self.graph.push(&node, "complete", (**predicate).clone());
                }
                node
            }
        };
        self.steps.insert(id, node.clone());
        Ok(node)
    }

    /// Keep the outcome of a type annotation. It may be unknown.
    fn check(&mut self, owner: &BlankNode, check: &Check) -> Result<()> {
        let node = self.graph.node("Check");
        self.graph.push(owner, "check", node.clone());
        self.graph.push(&node, "name", literal(&check.variable));
        self.graph.push(&node, "expected", literal(&check.expected));
        self.graph
            .push(&node, "result", literal(check.status.name()));
        self.graph.push(&node, "reason", literal(&check.reason));
        for fact in self.traces(check.evidence.as_slice())? {
            self.graph.push(&node, "evidence", fact);
        }
        Ok(())
    }

    /// Premises come before their conclusions in a trace.
    fn traces(&mut self, traces: &[Trace]) -> Result<Vec<BlankNode>> {
        let mut roots = Vec::new();
        for trace in traces {
            let owner = trace.owner();
            if let Some(data) = trace.data()
                && !self.sources.iter().any(|known| Rc::ptr_eq(known, data))
            {
                self.sources.push(data.clone());
            }
            for (id, fact) in trace.steps() {
                if self.facts.contains_key(&(owner, id)) {
                    continue;
                }
                let [s, p, o] = &fact.triple;
                let triple = [term(s)?, term(p)?, term(o)?];
                let node = self.graph.fact(&triple);
                match &fact.basis {
                    Basis::Asserted(_) => {
                        self.graph
                            .push(&node, "assertion", Literal::from(id as i64))
                    }
                    Basis::Derived { rule, premises } => {
                        let support = self.graph.node("Application");
                        self.graph.push(&node, "support", support.clone());
                        self.graph.push(&support, "ruleName", literal(rule));
                        for (i, premise) in premises.iter().enumerate() {
                            let input = self.facts[&(owner, *premise)].clone();
                            self.graph.indexed(&support, "input", i, input);
                        }
                        self.derived.push(triple);
                    }
                }
                self.facts.insert((owner, id), node);
            }
            roots.extend(
                trace
                    .roots()
                    .iter()
                    .map(|id| self.facts[&(owner, *id)].clone()),
            );
        }
        Ok(roots)
    }
}
