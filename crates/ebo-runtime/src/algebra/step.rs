//! One proof step. A match is a number in the shared result of its pattern
//! body. Its bindings, paths and derivations are rebuilt when someone asks.
use super::{Assertion, Evidence, Groups, Obligation};
use crate::{
    Ground,
    reason::{Arena, Trace},
    types::Check,
};
use ebo_core::Iri;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Debug, Clone)]
pub enum Step {
    Body { matches: Rc<Matches>, row: u32 },
    Group(Rc<Group>),
    Absent(Rc<Absent>),
}

#[derive(Debug)]
pub struct Group {
    pub column: String,
    pub required: usize,
    pub groups: Groups,
}

#[derive(Debug)]
pub struct Absent {
    pub pattern: String,
    pub complete: Vec<Iri>,
}

impl Evidence for Step {
    fn group(column: String, required: usize, groups: Groups<Self>) -> Self {
        Self::Group(Rc::new(Group {
            column,
            required,
            groups,
        }))
    }
    fn absent(pattern: String, complete: Vec<Iri>) -> Self {
        Self::Absent(Rc::new(Absent { pattern, complete }))
    }
}

impl Step {
    /// A match with explicit bindings instead of a pattern body.
    pub(crate) fn given(
        site: String,
        snapshot: Rc<str>,
        terms: BTreeMap<String, Ground>,
        derivations: Vec<Trace>,
        checks: Vec<Check>,
    ) -> Self {
        Self::Body {
            matches: Rc::new(Matches {
                body: Rc::new(Body { site, snapshot }),
                source: Source::Given { terms, derivations },
                checked: vec![(checks, Vec::new())],
            }),
            row: 0,
        }
    }

    /// The same value for all uses of one step.
    pub fn id(&self) -> (*const (), u32) {
        match self {
            Self::Body { matches, row } => (Rc::as_ptr(matches).cast(), *row),
            Self::Group(group) => (Rc::as_ptr(group).cast(), 0),
            Self::Absent(absent) => (Rc::as_ptr(absent).cast(), 0),
        }
    }

    pub fn body(&self) -> Option<Match<'_>> {
        match self {
            Self::Body { matches, row } => Some(matches.at(*row)),
            _ => None,
        }
    }
}

/// Where a match comes from.
#[derive(Debug)]
struct Body {
    site: String,
    snapshot: Rc<str>,
}

/// How the facts of a match bind the variables of its pattern body.
#[derive(Debug)]
pub(crate) struct Shape {
    body: Rc<Body>,
    arena: Rc<Arena>,
    atoms: usize,
    /// Each variable in name order, with an atom and a position that hold it.
    variables: Vec<(String, usize, usize)>,
}

impl Shape {
    pub fn new(
        site: String,
        snapshot: Rc<str>,
        arena: Rc<Arena>,
        atoms: usize,
        variables: Vec<(String, usize, usize)>,
    ) -> Rc<Self> {
        Rc::new(Self {
            body: Rc::new(Body { site, snapshot }),
            arena,
            atoms,
            variables,
        })
    }
}

#[derive(Debug)]
enum Source {
    /// One fact number per atom, match by match.
    Facts { shape: Rc<Shape>, facts: Vec<u32> },
    Given {
        terms: BTreeMap<String, Ground>,
        derivations: Vec<Trace>,
    },
}

/// Type checks of a match, and the promises they left open.
pub(crate) type Checked = (Vec<Check>, Vec<Obligation>);

/// All matches of one pattern body in one snapshot.
#[derive(Debug)]
pub struct Matches {
    body: Rc<Body>,
    source: Source,
    /// Per match, or empty if the pattern asks for no checks.
    checked: Vec<Checked>,
}

impl Matches {
    pub(crate) fn new(shape: Rc<Shape>, facts: Vec<u32>) -> Self {
        Self {
            body: shape.body.clone(),
            source: Source::Facts { shape, facts },
            checked: Vec::new(),
        }
    }
    pub(crate) fn check(&mut self, checked: Checked) {
        self.checked.push(checked);
    }
    pub(crate) fn has_checks(&self) -> bool {
        !self.checked.is_empty()
    }
    pub fn at(&self, row: u32) -> Match<'_> {
        Match {
            matches: self,
            row: row as usize,
        }
    }
}

/// One match with its evidence.
#[derive(Clone, Copy)]
pub struct Match<'a> {
    matches: &'a Matches,
    row: usize,
}

impl<'a> Match<'a> {
    pub fn site(self) -> &'a str {
        &self.matches.body.site
    }
    pub fn snapshot(self) -> &'a Rc<str> {
        &self.matches.body.snapshot
    }
    /// The bindings of all variables, private ones included, in name order.
    pub fn terms(self) -> Vec<(&'a str, &'a Ground)> {
        match &self.matches.source {
            Source::Facts { shape, facts } => shape
                .variables
                .iter()
                .map(|(name, atom, position)| {
                    let fact = facts[self.row * shape.atoms + atom] as usize;
                    let term = &shape.arena.facts()[fact].triple[*position];
                    (name.as_str(), term)
                })
                .collect(),
            Source::Given { terms, .. } => terms.iter().map(|(n, v)| (n.as_str(), v)).collect(),
        }
    }
    /// One proof per atom of the body, in source order.
    pub fn derivations(self) -> Vec<Trace> {
        match &self.matches.source {
            Source::Facts { shape, facts } => facts[self.row * shape.atoms..][..shape.atoms]
                .iter()
                .map(|&fact| shape.arena.trace(vec![fact as usize]))
                .collect(),
            Source::Given { derivations, .. } => derivations.clone(),
        }
    }
    /// The assertions under each derivation.
    pub fn paths(self) -> Vec<Vec<Rc<Assertion>>> {
        self.derivations().iter().map(Trace::assertions).collect()
    }
    pub fn checks(self) -> &'a [Check] {
        self.checked().map_or(&[], |(checks, _)| checks)
    }
    pub fn unproven(self) -> &'a [Obligation] {
        self.checked().map_or(&[], |(_, unproven)| unproven)
    }
    fn checked(self) -> Option<&'a Checked> {
        self.matches.checked.get(self.row)
    }
}
