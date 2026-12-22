//! Evidence for one selected graph. Number facts in discovery order, with
//! all input facts first. Every premise precedes its conclusion, including
//! on cyclic inputs. The proof arena is immutable after saturation.
mod reuse;
pub(crate) mod rules;
mod saturate;

use crate::{
    Ground,
    algebra::Assertion,
    graph::{Graph, Support, Triple},
    view::Data,
};
use ebo_core::Profile;
use std::{collections::HashSet, rc::Rc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Regime {
    None,
    Subclass,
    Rdfs,
    OwlRl,
}

impl Regime {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Subclass => "subclass",
            Self::Rdfs => "rdfsClosure",
            Self::OwlRl => "owlRL",
        }
    }
}

impl From<Profile> for Regime {
    fn from(p: Profile) -> Self {
        match p {
            Profile::None => Self::None,
            Profile::Subclass => Self::Subclass,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Fault {
    pub code: &'static str,
    pub message: String,
    pub notes: Vec<String>,
}

impl Fault {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            notes: Vec::new(),
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)?;
        for note in &self.notes {
            write!(f, "\n  {note}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Fault {}

#[derive(Debug)]
pub enum Basis {
    Asserted(Rc<Assertion>),
    Derived {
        rule: &'static str,
        premises: Vec<usize>,
    },
}

#[derive(Debug)]
pub struct Fact {
    pub triple: [Ground; 3],
    pub basis: Basis,
}

/// A ground rule firing. IDs refer to the current view only. All direct
/// supports may contain cycles. A Trace uses just one grounded, acyclic proof.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Derivation {
    pub conclusion: usize,
    pub rule: &'static str,
    pub premises: Vec<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Arena {
    facts: Vec<Fact>,
    pub(crate) supports: Option<Vec<Derivation>>,
    pub(crate) reused: usize,
    /// The complete input dataset, so evidence can be saved with its facts.
    pub(crate) data: Option<Rc<Data>>,
}

/// Fact IDs are local to this snapshot. A trace can keep several roots,
/// for example all the edges along a property path.
#[derive(Clone, Debug)]
pub struct Trace {
    arena: Rc<Arena>,
    roots: Vec<usize>,
}

impl Trace {
    pub fn conclusions(&self) -> impl Iterator<Item = &Fact> {
        self.roots.iter().map(|&id| &self.arena.facts[id])
    }

    /// The dataset that supplied these facts.
    pub(crate) fn data(&self) -> Option<&Rc<Data>> {
        self.arena.data.as_ref()
    }

    /// Fact numbers are unique only together with their arena.
    pub(crate) fn owner(&self) -> *const () {
        Rc::as_ptr(&self.arena).cast()
    }

    pub fn roots(&self) -> &[usize] {
        &self.roots
    }

    /// One postorder visit per fact. No recursion or expansion of shared subproofs.
    pub fn steps(&self) -> Vec<(usize, &Fact)> {
        self.arena.walk(&self.roots)
    }

    pub fn assertions(&self) -> Vec<Rc<Assertion>> {
        self.steps()
            .into_iter()
            .filter_map(|(_, fact)| match &fact.basis {
                Basis::Asserted(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }
}

impl Arena {
    pub fn seed(assertions: Vec<Rc<Assertion>>, track: bool) -> Self {
        Self {
            supports: track.then(Vec::new),
            reused: 0,
            data: None,
            facts: assertions
                .into_iter()
                .map(|a| Fact {
                    triple: a.triple.clone(),
                    basis: Basis::Asserted(a),
                })
                .collect(),
        }
    }

    pub fn close(
        &mut self,
        graph: &mut Graph,
        profile: Regime,
        previous: Option<&Self>,
    ) -> Result<(), Fault> {
        let stable = match previous {
            Some(old) if self.supports.is_some() && old.supports.is_some() => {
                self.reuse(graph, old)
            }
            _ => Vec::new(),
        };
        if profile != Regime::None {
            saturate::run(graph, self, profile, &stable)?;
        }
        if let Some(supports) = &mut self.supports {
            supports.sort_unstable();
            supports.dedup();
        }
        Ok(())
    }

    pub fn trace(self: &Rc<Self>, roots: Vec<usize>) -> Trace {
        Trace {
            arena: self.clone(),
            roots,
        }
    }

    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    fn walk(&self, roots: &[usize]) -> Vec<(usize, &Fact)> {
        let mut visited = HashSet::new();
        let mut stack: Vec<_> = roots.iter().rev().map(|&k| (k, false)).collect();
        let mut out = Vec::new();
        while let Some((k, after)) = stack.pop() {
            let fact = &self.facts[k];
            if after {
                out.push((k, fact));
            } else if visited.insert(k) {
                stack.push((k, true));
                if let Basis::Derived { premises, .. } = &fact.basis {
                    stack.extend(premises.iter().rev().map(|&id| (id, false)));
                }
            }
        }
        out
    }

    fn conflict(&self, rule: &str, premises: &[usize]) -> Fault {
        let mut fault = Fault::new("I001", format!("inconsistent owlRL view ({rule})"));
        for (id, fact) in self.walk(premises) {
            let why = match &fact.basis {
                Basis::Asserted(a) => format!(
                    "asserted at {}",
                    a.origins
                        .iter()
                        .map(|s| s.source.as_ref())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Basis::Derived { rule, premises } => format!("{rule} from {premises:?}"),
            };
            let [s, p, o] = &fact.triple;
            fault.notes.push(format!(
                "#{id} {} {} {} ({why})",
                s.text(),
                p.text(),
                o.text()
            ));
        }
        fault.notes.push(format!(
            "{rule} from {premises:?}. Resolve the conflicting assertions or inspect the raw graph."
        ));
        fault
    }
}

pub(crate) fn fact_id(graph: &Graph, row: &Triple) -> Option<usize> {
    match graph.index.support(row)? {
        Support::Asserted(ids) => Some(ids[0]),
        Support::Derived(id) => Some(*id),
        _ => unreachable!("streaming class paths do not occur in materialized views"),
    }
}
