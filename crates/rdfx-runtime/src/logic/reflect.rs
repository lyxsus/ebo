//! Inert descriptions. Blank nodes distinguish positions, shared slots,
//! derivation nodes and alternative firings even when two graphs are merged.
use super::{Clause, Data, Evidence, Part, Policy, Template};
use oxrdf::{BlankNode, Literal, NamedNode, Term, Triple};
use std::collections::BTreeMap;

#[derive(Default)]
struct Graph(Vec<Triple>);
fn vocab(name: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("urn:rdfx:logic:{name}"))
}

impl Graph {
    fn push(&mut self, s: &BlankNode, p: &str, o: impl Into<Term>) {
        self.0.push(Triple::new(s.clone(), vocab(p), o));
    }
    fn node(&mut self, kind: &str) -> BlankNode {
        let n = BlankNode::default();
        self.push(&n, "kind", vocab(kind));
        n
    }
    fn indexed(&mut self, s: &BlankNode, p: &str, i: usize, o: BlankNode) {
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
    fn finish(self) -> Data {
        Data::new(
            "reflection".into(),
            rdfx_data::Dataset::from_triples(self.0),
        )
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
        let root = g.node("Theory");
        for (i, c) in self.rules().iter().enumerate() {
            let id = g.clause(c);
            g.indexed(&root, "rule", i, id);
        }
        g.finish()
    }
}
impl Evidence {
    pub fn reflect(&self) -> Data {
        let mut g = Graph::default();
        let root = g.node("Evidence");
        let goal = g.atom(&self.goal.clone().map(Part::Name), &mut BTreeMap::new());
        g.push(&root, "goal", goal);
        g.push(
            &root,
            "snapshot",
            Literal::new_simple_literal(self.owner.view.identity()),
        );
        let Some(id) = self.id else {
            g.push(&root, "status", vocab("Unknown"));
            return g.finish();
        };
        g.push(&root, "status", vocab("Proved"));
        let mut facts = BTreeMap::<usize, BlankNode>::new();
        let result = &self.owner.result;
        for i in result.ancestors(id, true) {
            let row = self.owner.symbols.decode(&result.facts[i]);
            let fact = g.atom(&row.map(Part::Name), &mut BTreeMap::new());
            if i < result.given {
                g.push(&fact, "assertion", Literal::from(i as i64));
            }
            for firing in &result.supports[i] {
                let support = g.node("Application");
                g.push(&fact, "support", support.clone());
                g.push(&support, "ruleIndex", Literal::from(firing.rule as i64));
                for (j, input) in firing.inputs.iter().enumerate() {
                    g.indexed(&support, "input", j, facts[input].clone());
                }
            }
            facts.insert(i, fact);
        }
        g.push(&root, "root", facts[&id].clone());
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
                    rdfx_kernel::Step::Assume(n) => {
                        let node = graph.node("Assumption");
                        graph.push(&node, "premiseIndex", Literal::from(i64::from(*n)));
                        node
                    }
                    rdfx_kernel::Step::Apply { rule, inputs } => {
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
