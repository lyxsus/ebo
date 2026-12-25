//! Evidence for one selected graph. Number facts in discovery order, with
//! all input facts first. Every premise precedes its conclusion, including
//! on cyclic inputs. The proof arena is immutable after saturation.
mod reuse;
pub(crate) mod rules;
mod saturate;

use crate::{
    Ground,
    algebra::{Assertion, Origin},
    graph::{Graph, Support, Terms, Triple},
    view::Data,
};
use ebo_core::Profile;
use oxrdf::GraphName;
use std::{cell::OnceCell, collections::HashSet, rc::Rc, sync::Arc};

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

/// A variable of a rule, numbered from 0, or a name it mentions.
#[derive(Clone, Debug)]
pub enum RuleTerm {
    Var(usize),
    Name(oxrdf::Term),
}
/// A rule of a profile, for an engine that numbers names itself. A clash has
/// no conclusion.
#[derive(Clone, Debug)]
pub struct RuleClause {
    pub name: &'static str,
    pub body: Vec<[RuleTerm; 3]>,
    pub head: [RuleTerm; 3],
}
/// The rules of a profile as `rules.ebo` writes them.
pub fn rule_clauses(profile: Regime) -> Vec<RuleClause> {
    rules::clauses(profile)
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

pub enum Basis<'a> {
    Asserted(&'a Rc<Assertion>),
    Derived {
        rule: &'static str,
        premises: &'a [usize],
    },
}

/// One fact of a view. Its evidence is put together when someone asks.
#[derive(Clone, Copy)]
pub struct Fact<'a> {
    pub triple: [&'a Ground; 3],
    arena: &'a Arena,
    id: usize,
}

impl<'a> Fact<'a> {
    pub fn basis(self) -> Basis<'a> {
        match self.arena.firing(self.id) {
            Some((rule, premises)) => Basis::Derived { rule, premises },
            None => Basis::Asserted(self.arena.assertion(self.id)),
        }
    }
    pub fn is_derived(self) -> bool {
        self.id >= self.arena.stated
    }
}

/// A ground rule firing. IDs refer to the current view only. All direct
/// supports may contain cycles. A Trace uses just one grounded, acyclic proof.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Derivation {
    pub conclusion: usize,
    pub rule: &'static str,
    pub premises: Vec<usize>,
}

/// Where the assertions of a view come from.
#[derive(Debug)]
pub(crate) struct Input {
    /// The complete input dataset, so evidence can be saved with its facts.
    data: Rc<Data>,
    name: GraphName,
    label: Rc<str>,
}

/// A fact is a row of term numbers. An assertion is looked up in the dataset
/// when someone asks for it, and every later request gets the same one.
#[derive(Debug)]
pub(crate) struct Arena {
    terms: Arc<Terms>,
    rows: Rows,
    /// The first facts are the triples of the input graph in order.
    stated: usize,
    /// The rule of each derived fact and the end of its premises.
    rules: Vec<(&'static str, usize)>,
    premises: Vec<usize>,
    pub(crate) supports: Option<Vec<Derivation>>,
    pub(crate) reused: usize,
    input: Input,
    assertions: OnceCell<Assertions>,
}

/// Room for the assertions of a view, made a block at a time.
type Block = Box<[OnceCell<Rc<Assertion>>]>;
type Assertions = Box<[OnceCell<Block>]>;
const BLOCK: usize = 256;

/// The row of each fact. Revisions share all but their edits.
#[derive(Debug, Default)]
struct Rows {
    shared: Arc<Vec<Triple>>,
    /// Numbers of shared rows that this revision lacks, in order.
    gone: Vec<u32>,
    added: Vec<Triple>,
}

impl Rows {
    fn len(&self) -> usize {
        self.shared.len() - self.gone.len() + self.added.len()
    }
    fn get(&self, id: usize) -> &Triple {
        // Count the gone rows that come before the fact.
        let (mut low, mut high) = (0, self.gone.len());
        while low < high {
            let middle = (low + high) / 2;
            if self.gone[middle] as usize - middle <= id {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let place = id + low;
        match place.checked_sub(self.shared.len()) {
            None => &self.shared[place],
            Some(added) => &self.added[added],
        }
    }
    /// Without the facts `removed`, given in order, and with `added`.
    fn revised(&self, removed: &[usize], added: &[Triple]) -> Self {
        let mut gone = self.gone.clone();
        let mut more = self.added.clone();
        let kept = self.shared.len() - self.gone.len();
        for &id in removed.iter().rev() {
            match id.checked_sub(kept) {
                Some(at) => {
                    more.remove(at);
                }
                None => {
                    let skipped = (0..self.gone.len())
                        .take_while(|&i| self.gone[i] as usize - i <= id)
                        .count();
                    gone.push((id + skipped) as u32);
                }
            }
        }
        gone.sort_unstable();
        more.extend_from_slice(added);
        Self {
            shared: self.shared.clone(),
            gone,
            added: more,
        }
    }
}

/// Fact IDs are local to this snapshot. A trace can keep several roots,
/// for example all the edges along a property path.
#[derive(Clone, Debug)]
pub struct Trace {
    arena: Rc<Arena>,
    roots: Vec<usize>,
}

impl Trace {
    pub fn conclusions(&self) -> impl Iterator<Item = Fact<'_>> {
        self.roots.iter().map(|&id| self.arena.fact(id))
    }

    /// The dataset that supplied these facts.
    pub(crate) fn data(&self) -> &Rc<Data> {
        &self.arena.input.data
    }

    /// Fact numbers are unique only together with their arena.
    pub(crate) fn owner(&self) -> *const () {
        Rc::as_ptr(&self.arena).cast()
    }

    pub fn roots(&self) -> &[usize] {
        &self.roots
    }

    /// One postorder visit per fact. No recursion or expansion of shared subproofs.
    pub fn steps(&self) -> Vec<(usize, Fact<'_>)> {
        let steps = self.arena.walk(&self.roots).into_iter();
        steps.map(|id| (id, self.arena.fact(id))).collect()
    }

    pub fn assertions(&self) -> Vec<Rc<Assertion>> {
        self.arena
            .walk(&self.roots)
            .into_iter()
            .filter(|&id| id < self.arena.stated)
            .map(|id| self.arena.assertion(id).clone())
            .collect()
    }
}

impl Arena {
    pub fn seed(data: Rc<Data>, name: GraphName, rows: Vec<Triple>, track: bool) -> Self {
        Self {
            terms: Arc::default(),
            stated: rows.len(),
            rows: Rows {
                shared: Arc::new(rows),
                ..Rows::default()
            },
            rules: Vec::new(),
            premises: Vec::new(),
            supports: track.then(Vec::new),
            reused: 0,
            input: Input {
                label: data.source.as_str().into(),
                data,
                name,
            },
            assertions: OnceCell::new(),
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
        self.terms = graph.terms.clone();
        Ok(())
    }

    pub fn trace(self: &Rc<Self>, roots: Vec<usize>) -> Trace {
        Trace {
            arena: self.clone(),
            roots,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The evidence of a revision of a view without rules: the facts `removed`
    /// are gone, given in order, and `added` come after the others.
    pub fn revised(
        &self,
        data: Rc<Data>,
        terms: Arc<Terms>,
        removed: &[usize],
        added: &[Triple],
    ) -> Self {
        let rows = self.rows.revised(removed, added);
        let tracked = self.supports.is_some();
        Self {
            terms,
            stated: rows.len(),
            reused: if tracked {
                self.len() - removed.len()
            } else {
                0
            },
            rows,
            rules: Vec::new(),
            premises: Vec::new(),
            supports: tracked.then(Vec::new),
            input: Input {
                label: data.source.as_str().into(),
                data,
                name: self.input.name.clone(),
            },
            assertions: OnceCell::new(),
        }
    }

    pub fn fact(&self, id: usize) -> Fact<'_> {
        Fact {
            triple: self.rows.get(id).map(|term| self.terms.value(term)),
            arena: self,
            id,
        }
    }

    pub fn facts(&self) -> impl ExactSizeIterator<Item = Fact<'_>> {
        (0..self.len()).map(|id| self.fact(id))
    }

    pub fn term(&self, fact: usize, position: usize) -> &Ground {
        self.terms.value(self.rows.get(fact)[position])
    }

    fn derive(&mut self, row: Triple, rule: &'static str, premises: &[usize]) {
        Arc::make_mut(&mut self.rows.shared).push(row);
        self.premises.extend_from_slice(premises);
        self.rules.push((rule, self.premises.len()));
    }

    /// The rule and the premises of a derived fact.
    fn firing(&self, id: usize) -> Option<(&'static str, &[usize])> {
        let at = id.checked_sub(self.stated)?;
        let start = at.checked_sub(1).map_or(0, |before| self.rules[before].1);
        let (rule, end) = self.rules[at];
        Some((rule, &self.premises[start..end]))
    }

    fn origins(&self, id: usize) -> Vec<Rc<Origin>> {
        let Input { data, name, label } = &self.input;
        let graph = data.dataset.graph(name).expect("selected graph");
        let row = graph.rows().nth(id).expect("asserted fact");
        data.origins(name, graph, row, label)
    }

    fn assertion(&self, id: usize) -> &Rc<Assertion> {
        let blocks = self.stated.div_ceil(BLOCK);
        let all = self
            .assertions
            .get_or_init(|| (0..blocks).map(|_| OnceCell::new()).collect());
        let block = all[id / BLOCK].get_or_init(|| (0..BLOCK).map(|_| OnceCell::new()).collect());
        block[id % BLOCK].get_or_init(|| {
            let origins = self.origins(id);
            Rc::new(Assertion {
                triple: self.fact(id).triple.map(Ground::clone),
                events: origins
                    .iter()
                    .flat_map(|o| o.events.iter().copied())
                    .collect(),
                ranges: origins
                    .iter()
                    .flat_map(|o| o.ranges.iter().copied())
                    .collect(),
                origins,
            })
        })
    }

    fn walk(&self, roots: &[usize]) -> Vec<usize> {
        let mut visited = HashSet::new();
        let mut stack: Vec<_> = roots.iter().rev().map(|&k| (k, false)).collect();
        let mut out = Vec::new();
        while let Some((k, after)) = stack.pop() {
            if after {
                out.push(k);
            } else if visited.insert(k) {
                stack.push((k, true));
                if let Some((_, premises)) = self.firing(k) {
                    stack.extend(premises.iter().rev().map(|&id| (id, false)));
                }
            }
        }
        out
    }

    fn conflict(&self, terms: &Terms, rule: &str, premises: &[usize]) -> Fault {
        let mut fault = Fault::new("I001", format!("inconsistent owlRL view ({rule})"));
        for id in self.walk(premises) {
            let why = match self.firing(id) {
                None => format!(
                    "asserted at {}",
                    self.origins(id)
                        .iter()
                        .map(|s| s.source.as_ref())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some((rule, premises)) => format!("{rule} from {premises:?}"),
            };
            let [s, p, o] = self.rows.get(id).map(|term| terms.value(term).text());
            fault.notes.push(format!("#{id} {s} {p} {o} ({why})"));
        }
        fault.notes.push(format!(
            "{rule} from {premises:?}. Resolve the conflicting assertions or inspect the raw graph."
        ));
        fault
    }
}

pub(crate) fn fact_id(graph: &Graph, row: &Triple) -> Option<usize> {
    Some(graph.index.fact(graph.index.edge(row)?))
}
