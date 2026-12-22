//! Shared term and pattern lowering, plus the offline M1 request profile.
mod pattern;
mod resolve;
mod vocabulary;

use ebo_syntax::TextRange;
use oxrdf::{NamedNode, Term};
use std::{collections::BTreeMap, sync::Arc};

pub use pattern::{lower_body, lower_pattern};
pub use resolve::{prepare, prepare_at};
pub use vocabulary::{Vocabularies, resource_iri};

/// Identity is the exact RDF IRI. Allocation identity has no significance.
pub type Iri = Arc<NamedNode>;
pub type Key = Vec<Iri>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located<T> {
    pub value: T,
    pub range: TextRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    None,
    Subclass,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub resource: Located<String>,
    pub profile: Located<Profile>,
}

/// IRI identity stays native. Other RDF terms use the unambiguous N-Triples
/// spelling with the original lexical form and a load-scoped blank label.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ground {
    Iri(Iri),
    Other(Arc<str>),
}

impl Ground {
    pub fn text(&self) -> &str {
        match self {
            Self::Iri(n) => n.as_str(),
            Self::Other(s) => s,
        }
    }
}

impl From<Term> for Ground {
    fn from(value: Term) -> Self {
        match value {
            Term::NamedNode(node) => Self::Iri(Arc::new(node)),
            term => Self::Other(term.to_string().into()),
        }
    }
}

/// A slot number is local to a single pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Port {
    Slot(usize),
    Constant(Ground),
}

#[derive(Debug)]
pub struct Atom {
    pub subject: Located<Port>,
    pub predicate: Located<Iri>,
    pub object: Located<Port>,
}

#[derive(Debug)]
pub struct Column {
    pub slot: Located<usize>,
    pub hint: Option<Located<Iri>>,
}

#[derive(Debug)]
pub struct Pattern {
    variables: Vec<String>,
    columns: Vec<Column>,
    atoms: Vec<Atom>,
}

impl Pattern {
    /// All slots, including private slots, in lexicographic name order.
    pub fn variables(&self) -> &[String] {
        &self.variables
    }

    /// Public slots in signature order.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.columns
            .iter()
            .map(|c| self.variables[c.slot.value].as_str())
    }

    /// The atom index is also the path index in a grounded witness.
    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    snapshot: Snapshot,
    pattern: Arc<Pattern>,
    selected: Key,
    vocabularies: BTreeMap<String, Iri>,
    pub match_range: TextRange,
    pub why_range: TextRange,
}

impl Request {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn pattern(&self) -> &Pattern {
        &self.pattern
    }

    pub fn selected(&self) -> &[Iri] {
        &self.selected
    }

    pub fn vocabularies(&self) -> &BTreeMap<String, Iri> {
        &self.vocabularies
    }
}
