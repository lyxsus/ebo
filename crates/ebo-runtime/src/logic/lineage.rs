//! Follow a fact through every rule program that produced it. A conclusion
//! becomes an ordinary assertion of a new graph. Its origin keeps the
//! derivation, so a later query can still find the rules and first sources.
use super::{Clause, Derivation, Part, search::Firing};
use crate::{
    Ground,
    algebra::{Assertion, Origin},
    reason::Basis,
};
use serde_json::{Value as Json, json};
use std::{collections::HashMap, fmt, rc::Rc};

/// One fact of one finished derivation.
#[derive(Clone)]
pub struct Justification {
    pub(crate) run: Rc<Derivation>,
    pub(crate) id: usize,
}

impl fmt::Debug for Justification {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Justification({})", self.id)
    }
}

/// A rule firing. Inputs are positions in the surrounding lineage.
pub struct Support<'a> {
    pub(crate) run: &'a Rc<Derivation>,
    pub rule: usize,
    pub inputs: Vec<usize>,
}

impl Support<'_> {
    pub fn clause(&self) -> &Clause {
        &self.run.policy.rules()[self.rule]
    }
}

pub struct ProofFact<'a> {
    pub(crate) key: Key,
    /// Position among the assertions of the snapshot it was read from.
    pub(crate) index: Option<usize>,
    pub triple: [Ground; 3],
    /// Places that state this fact without a rule.
    pub sources: Vec<&'a Origin>,
    pub supports: Vec<Support<'a>>,
}

/// Identity of a described fact, stable while its owner is alive.
pub(crate) type Key = (*const (), usize);

#[derive(Clone, Copy)]
enum Node<'a> {
    Fact(&'a Rc<Assertion>, Option<usize>),
    Rule(&'a Rc<Derivation>, usize),
}

impl<'a> Node<'a> {
    fn of(run: &'a Rc<Derivation>, id: usize) -> Self {
        run.assertion(id)
            .map_or(Self::Rule(run, id), |a| Self::Fact(a, Some(id)))
    }

    fn key(self) -> Key {
        match self {
            Self::Fact(a, _) => (Rc::as_ptr(a).cast(), usize::MAX),
            Self::Rule(run, id) => (Rc::as_ptr(run).cast(), id),
        }
    }

    /// Original sources and alternative firings. A fact that a derivation
    /// only passed through keeps the origins it had before.
    fn expand(self) -> (Vec<&'a Origin>, Vec<(&'a Rc<Derivation>, &'a Firing)>) {
        let mut sources = Vec::new();
        let mut firings: Vec<(&Rc<Derivation>, &Firing)> = Vec::new();
        let mut todo = vec![self];
        while let Some(node) = todo.pop() {
            match node {
                Self::Fact(a, _) => {
                    for origin in &a.origins {
                        match &origin.proof {
                            None => sources.push(origin.as_ref()),
                            Some(j) => todo.push(Self::of(&j.run, j.id)),
                        }
                    }
                }
                Self::Rule(run, id) => {
                    for firing in &run.result.supports[id] {
                        if !firings
                            .iter()
                            .any(|(r, f)| Rc::ptr_eq(r, run) && *f == firing)
                        {
                            firings.push((run, firing));
                        }
                    }
                }
            }
        }
        (sources, firings)
    }
}

impl Derivation {
    pub(crate) fn assertion(&self, id: usize) -> Option<&Rc<Assertion>> {
        if id >= self.result.given {
            return None;
        }
        match self.view.fact(id).basis() {
            Basis::Asserted(a) => Some(a),
            Basis::Derived { .. } => unreachable!("rules start from a raw snapshot"),
        }
    }
}

/// Whether some rule produced this fact.
pub fn is_derived(a: &Rc<Assertion>) -> bool {
    a.origins.iter().any(|o| o.proof.is_some()) && !Node::Fact(a, None).expand().1.is_empty()
}

/// Whether some source states this fact without a rule.
pub(crate) fn is_stated(a: &Rc<Assertion>) -> bool {
    !Node::Fact(a, None).expand().0.is_empty()
}

/// Every fact behind this one, premises first and the fact itself last.
/// A shared premise occurs once.
pub fn lineage(a: &Rc<Assertion>) -> Vec<ProofFact<'_>> {
    let mut seen = HashMap::<Key, usize>::new();
    let mut out: Vec<ProofFact<'_>> = Vec::new();
    let mut todo = vec![(Node::Fact(a, None), false)];
    while let Some((node, ready)) = todo.pop() {
        if seen.contains_key(&node.key()) {
            continue;
        }
        let (sources, firings) = node.expand();
        if !ready {
            todo.push((node, true));
            for (run, firing) in firings.iter().rev() {
                todo.extend(
                    firing
                        .inputs
                        .iter()
                        .rev()
                        .map(|&i| (Node::of(run, i), false)),
                );
            }
            continue;
        }
        let (triple, index) = match node {
            Node::Fact(a, index) => (a.triple.clone(), index),
            Node::Rule(run, id) => (
                run.symbols.decode(&run.result.facts[id]).map(Ground::Iri),
                None,
            ),
        };
        seen.insert(node.key(), out.len());
        out.push(ProofFact {
            key: node.key(),
            index,
            triple,
            sources,
            supports: firings
                .into_iter()
                .map(|(run, firing)| Support {
                    run,
                    rule: firing.rule,
                    inputs: firing
                        .inputs
                        .iter()
                        .map(|&i| seen[&Node::of(run, i).key()])
                        .collect(),
                })
                .collect(),
        });
    }
    out
}

pub(crate) fn origin(o: &Origin) -> Json {
    json!({"source":&*o.source,"events":o.events,
        "ranges":o.ranges.iter().map(|r|[u32::from(r.start()),u32::from(r.end())]).collect::<Vec<_>>()})
}

/// The lineage as data. The last fact is the one explained.
pub fn report(a: &Rc<Assertion>) -> Json {
    lineage(a)
        .iter()
        .enumerate()
        .map(|(i, fact)| {
            let mut item = json!({"id":i,"triple":fact.triple.each_ref().map(Ground::text)});
            if !fact.sources.is_empty() {
                item["origins"] = fact.sources.iter().map(|o| origin(o)).collect();
            }
            if !fact.supports.is_empty() {
                item["supports"] = fact
                    .supports
                    .iter()
                    .map(|s| {
                        let c = s.clause();
                        json!({"rule":s.rule,"inputs":s.inputs,
                            "body":c.body().iter().map(|t|t.each_ref().map(Part::text)).collect::<Vec<_>>(),
                            "head":c.head().each_ref().map(Part::text)})
                    })
                    .collect();
            }
            item
        })
        .collect()
}
