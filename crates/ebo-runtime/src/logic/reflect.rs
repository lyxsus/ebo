//! Inert descriptions. Blank nodes distinguish positions, shared slots,
//! derivation nodes and alternative firings even when two graphs are merged.
use super::{Clause, Data, Derivation, Evidence, Part, Policy, Template};
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple, vocab::rdf};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Graph(Vec<Triple>);
fn vocab(name: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("urn:ebo:logic:{name}"))
}

pub(super) fn literal(text: &str) -> Literal {
    Literal::new_simple_literal(text)
}

impl Graph {
    pub(super) fn push(&mut self, s: &BlankNode, p: &str, o: impl Into<Term>) {
        self.0.push(Triple::new(s.clone(), vocab(p), o));
    }
    pub(super) fn symbol(&mut self, s: &BlankNode, p: &str, name: &str) {
        self.push(s, p, vocab(name));
    }
    pub(super) fn node(&mut self, kind: &str) -> BlankNode {
        let n = BlankNode::default();
        self.push(&n, "kind", vocab(kind));
        n
    }
    pub(super) fn indexed(&mut self, s: &BlankNode, p: &str, i: usize, o: BlankNode) {
        let item = BlankNode::default();
        self.push(s, p, item.clone());
        self.push(&item, "index", Literal::from(i as i64));
        self.push(&item, "value", o);
    }
    fn atom(&mut self, t: &Template, vars: &mut BTreeMap<String, BlankNode>) -> BlankNode {
        let id = self.node("Atom");
        for (role, part) in ["subject", "predicate", "object"].into_iter().zip(t) {
            match part {
                Part::Name(n) => self.push(&id, role, (**n).clone()),
                Part::Var(name) => {
                    let slot = vars.entry(name.clone()).or_insert_with(|| {
                        let slot = self.node("Slot");
                        self.push(&slot, "name", Literal::new_simple_literal(name.as_str()));
                        slot
                    });
                    self.push(&id, role, slot.clone());
                }
            }
        }
        id
    }
    /// Describe a ground triple and tie the description to the statement
    /// itself. Reification does not assert the statement.
    pub(super) fn fact(&mut self, [s, p, o]: &[Term; 3]) -> BlankNode {
        let id = self.node("Atom");
        for (role, term) in ["subject", "predicate", "object"]
            .into_iter()
            .zip([s, p, o])
        {
            self.push(&id, role, term.clone());
        }
        // Entailment regimes may place a literal in subject position.
        let subject: Option<NamedOrBlankNode> = match s {
            Term::NamedNode(n) => Some(n.clone().into()),
            Term::BlankNode(b) => Some(b.clone().into()),
            _ => None,
        };
        if let (Some(s), Term::NamedNode(p)) = (subject, p) {
            self.0.push(Triple::new(
                id.clone(),
                rdf::REIFIES.into_owned(),
                Triple::new(s, p.clone(), o.clone()),
            ));
        }
        id
    }
    fn clause(&mut self, c: &Clause) -> BlankNode {
        let id = self.node("Rule");
        let mut vars = BTreeMap::new();
        for (i, t) in c.body.iter().enumerate() {
            let atom = self.atom(t, &mut vars);
            self.indexed(&id, "premise", i, atom);
        }
        let head = self.atom(&c.head, &mut vars);
        self.push(&id, "head", head);
        id
    }
    fn theory(&mut self, policy: &Policy) -> BlankNode {
        let root = self.node("Theory");
        for (i, c) in policy.rules().iter().enumerate() {
            let id = self.clause(c);
            self.indexed(&root, "rule", i, id);
        }
        root
    }
    /// Every premise of a listed fact must also be listed. Facts are numbered
    /// in dependency order.
    fn facts(&mut self, run: &Derivation, ids: BTreeSet<usize>) -> BTreeMap<usize, BlankNode> {
        let mut facts = BTreeMap::<usize, BlankNode>::new();
        for i in ids {
            let row = run.symbols.decode(&run.result.facts[i]);
            let fact = self.fact(&row.map(|n| (*n).clone().into()));
            if i < run.result.given {
                self.push(&fact, "assertion", Literal::from(i as i64));
            }
            for firing in &run.result.supports[i] {
                let support = self.node("Application");
                self.push(&fact, "support", support.clone());
                self.push(&support, "ruleIndex", Literal::from(firing.rule as i64));
                for (j, input) in firing.inputs.iter().enumerate() {
                    self.indexed(&support, "input", j, facts[input].clone());
                }
            }
            facts.insert(i, fact);
        }
        facts
    }
    /// One node per fact, shared by all proofs of the closure. Reflecting the
    /// evidence of each conclusion separately would repeat common premises.
    pub(crate) fn derivation(&mut self, run: &Derivation) {
        let root = self.node("Derivation");
        self.push(&root, "snapshot", literal(run.view.identity()));
        let theory = self.theory(&run.policy);
        self.push(&root, "theory", theory);
        let facts = self.facts(run, (0..run.result.facts.len()).collect());
        for fact in facts.into_values().skip(run.result.given) {
            self.push(&root, "conclusion", fact);
        }
    }
    pub(crate) fn evidence(&mut self, e: &Evidence, theory: bool) {
        let root = self.node("Evidence");
        let goal = self.atom(&e.goal.clone().map(Part::Name), &mut BTreeMap::new());
        self.push(&root, "goal", goal);
        self.push(&root, "snapshot", literal(e.owner.view.identity()));
        if theory {
            let policy = self.theory(&e.owner.policy);
            self.push(&root, "theory", policy);
        }
        let Some(id) = e.id else {
            self.symbol(&root, "status", "Unknown");
            return;
        };
        self.symbol(&root, "status", "Proved");
        let facts = self.facts(&e.owner, e.owner.result.ancestors(id, true));
        self.push(&root, "root", facts[&id].clone());
    }
    pub(crate) fn finish(self) -> Data {
        Data::new("reflection".into(), ebo_data::Dataset::from_triples(self.0))
    }
    pub(crate) fn into_triples(self) -> Vec<Triple> {
        self.0
    }
}

impl Clause {
    pub fn reflect(&self) -> Data {
        let mut g = Graph::default();
        g.clause(self);
        g.finish()
    }
}
impl Policy {
    pub fn reflect(&self) -> Data {
        let mut g = Graph::default();
        g.theory(self);
        g.finish()
    }
}
impl Evidence {
    pub fn reflect(&self) -> Data {
        let mut g = Graph::default();
        g.evidence(self, false);
        g.finish()
    }
}

impl Derivation {
    pub fn reflect(&self) -> Data {
        let mut g = Graph::default();
        g.derivation(self);
        g.finish()
    }
}

impl super::RuleProof {
    pub fn reflect(&self) -> Data {
        let mut graph = Graph::default();
        let root = graph.node("RuleProof");
        let clause = graph.clause(self.claim());
        graph.push(&root, "claim", clause);
        graph.push(&root, "status", vocab(self.status()));
        if let Ok(proof) = self.steps() {
            let mut nodes = Vec::<BlankNode>::new();
            for step in proof {
                let node = match step {
                    ebo_kernel::Step::Assume(n) => {
                        let node = graph.node("Assumption");
                        graph.push(&node, "premiseIndex", Literal::from(i64::from(*n)));
                        node
                    }
                    ebo_kernel::Step::Apply { rule, inputs } => {
                        let node = graph.node("Application");
                        graph.push(&node, "ruleIndex", Literal::from(i64::from(*rule)));
                        for (j, &i) in inputs.iter().enumerate() {
                            graph.indexed(&node, "input", j, nodes[i as usize].clone());
                        }
                        node
                    }
                };
                nodes.push(node);
            }
            if let Some(n) = nodes.pop() {
                graph.push(&root, "root", n);
            }
        }
        graph.finish()
    }
}
