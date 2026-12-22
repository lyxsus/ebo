//! Inert descriptions of query answers. Each fact and each shared witness
//! step gets one node, however many rows or witnesses refer to it.
use super::{
    Derivation, Evidence, Part, Policy, Result,
    lineage::{Key, lineage},
    reflect::{Graph, literal},
};
use crate::{
    Ground,
    algebra::{Assertion, Proof, Rows, Selection, Step},
    reason::{Basis, Trace},
    types::Check,
    view::Data,
};
use oxrdf::{BlankNode, Literal, Term};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
    str::FromStr,
};

fn term(g: &Ground) -> Result<Term> {
    match g {
        Ground::Iri(i) => Ok((**i).clone().into()),
        Ground::Other(s) => Term::from_str(s).map_err(|e| format!("cannot reflect {s} ({e})")),
    }
}

fn terms(triple: &[Ground; 3]) -> Result<[Term; 3]> {
    let [s, p, o] = triple;
    Ok([term(s)?, term(p)?, term(o)?])
}

/// Describe every selected row of an answer with all of its witnesses.
pub fn explain(rows: &Rows, selection: &Selection) -> Result<Data> {
    let mut graph = Graph::default();
    Explainer::new(&mut graph).answer(rows, selection)?;
    Ok(graph.finish())
}

pub(crate) struct Explainer<'g> {
    graph: &'g mut Graph,
    facts: HashMap<Key, BlankNode>,
    theories: HashMap<*const Policy, (BlankNode, Vec<BlankNode>)>,
    steps: HashMap<*const Step, BlankNode>,
    /// Datasets that supplied a fact, in order of first use.
    pub sources: Vec<Rc<Data>>,
    /// Facts that only a rule or a snapshot profile established.
    pub derived: Vec<[Term; 3]>,
}

impl<'g> Explainer<'g> {
    pub fn new(graph: &'g mut Graph) -> Self {
        Self {
            graph,
            facts: HashMap::new(),
            theories: HashMap::new(),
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
            if let Some(data) = trace.data() {
                self.source(data);
            }
            for (id, fact) in trace.steps() {
                if self.facts.contains_key(&(owner, id)) {
                    continue;
                }
                let node = match &fact.basis {
                    Basis::Asserted(a) => self.assertion(a, id)?,
                    Basis::Derived { rule, premises } => {
                        let triple = terms(&fact.triple)?;
                        let node = self.graph.fact(&triple);
                        let support = self.graph.node("Application");
                        self.graph.push(&node, "support", support.clone());
                        self.graph.push(&support, "ruleName", literal(rule));
                        for (i, premise) in premises.iter().enumerate() {
                            let input = self.facts[&(owner, *premise)].clone();
                            self.graph.indexed(&support, "input", i, input);
                        }
                        self.derived.push(triple);
                        node
                    }
                };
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

    fn source(&mut self, data: &Rc<Data>) {
        if !self.sources.iter().any(|known| Rc::ptr_eq(known, data)) {
            self.sources.push(data.clone());
        }
    }

    /// Describe one asserted fact. If a rule program put it into the graph,
    /// describe the rules and facts behind it too.
    fn assertion(&mut self, a: &Rc<Assertion>, index: usize) -> Result<BlankNode> {
        let mut nodes = Vec::new();
        for fact in lineage(a) {
            if let Some(node) = self.facts.get(&fact.key) {
                nodes.push(node.clone());
                continue;
            }
            let triple = terms(&fact.triple)?;
            let node = self.graph.fact(&triple);
            if fact.sources.is_empty() {
                self.derived.push(triple);
            } else {
                let index = fact.index.unwrap_or(index);
                self.graph
                    .push(&node, "assertion", Literal::from(index as i64));
            }
            for s in fact.supports {
                let inputs = s.inputs.iter().map(|&i| nodes[i].clone()).collect();
                self.firing(&node, s.run, s.rule, inputs, true);
            }
            self.facts.insert(fact.key, node.clone());
            nodes.push(node);
        }
        Ok(nodes.pop().expect("a lineage ends in its fact"))
    }

    fn theory(&mut self, run: &Derivation) -> &(BlankNode, Vec<BlankNode>) {
        self.theories
            .entry(Rc::as_ptr(&run.policy))
            .or_insert_with(|| self.graph.theory(&run.policy))
    }

    fn firing(
        &mut self,
        fact: &BlankNode,
        run: &Derivation,
        rule: usize,
        inputs: Vec<BlankNode>,
        link: bool,
    ) {
        let support = self.graph.node("Application");
        self.graph.push(fact, "support", support.clone());
        self.graph
            .push(&support, "ruleIndex", Literal::from(rule as i64));
        if link {
            let rule = self.theory(run).1[rule].clone();
            self.graph.push(&support, "rule", rule);
        }
        for (i, input) in inputs.into_iter().enumerate() {
            self.graph.indexed(&support, "input", i, input);
        }
    }

    /// Every premise of a listed fact must also be listed. Facts are numbered
    /// in dependency order.
    fn closure(
        &mut self,
        run: &Rc<Derivation>,
        ids: BTreeSet<usize>,
        link: bool,
    ) -> BTreeMap<usize, BlankNode> {
        self.source(run.data());
        let mut facts = BTreeMap::<usize, BlankNode>::new();
        for i in ids {
            let node = if let Some(a) = run.assertion(i) {
                self.assertion(a, i).expect("rules accept IRI facts only")
            } else {
                let triple = run
                    .symbols
                    .decode(&run.result.facts[i])
                    .map(|n| (*n).clone().into());
                let node = self.graph.fact(&triple);
                self.derived.push(triple);
                for f in &run.result.supports[i] {
                    let inputs = f.inputs.iter().map(|j| facts[j].clone()).collect();
                    self.firing(&node, run, f.rule, inputs, link);
                }
                node
            };
            facts.insert(i, node);
        }
        facts
    }

    pub fn derivation(&mut self, run: &Rc<Derivation>) {
        let root = self.graph.node("Derivation");
        self.graph
            .push(&root, "snapshot", literal(run.view.identity()));
        let theory = self.theory(run).0.clone();
        self.graph.push(&root, "theory", theory);
        let facts = self.closure(run, (0..run.result.facts.len()).collect(), true);
        for fact in facts.into_values().skip(run.result.given) {
            self.graph.push(&root, "conclusion", fact);
        }
    }

    /// Return whether there is a proof. Without its theory, a proof refers
    /// to rules by number only.
    pub fn evidence(&mut self, e: &Evidence, theory: bool) -> bool {
        let root = self.graph.node("Evidence");
        let goal = self
            .graph
            .atom(&e.goal.clone().map(Part::Name), &mut BTreeMap::new());
        self.graph.push(&root, "goal", goal);
        self.graph
            .push(&root, "snapshot", literal(e.owner.view.identity()));
        if theory {
            let policy = self.theory(&e.owner).0.clone();
            self.graph.push(&root, "theory", policy);
        }
        let Some(id) = e.id else {
            self.graph.symbol(&root, "status", "Unknown");
            return false;
        };
        self.graph.symbol(&root, "status", "Proved");
        let ids = e.owner.result.ancestors(id, true);
        let facts = self.closure(&e.owner, ids, theory);
        self.graph.push(&root, "root", facts[&id].clone());
        true
    }
}
