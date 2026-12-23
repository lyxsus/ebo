//! A graph stores each name once. Its triples are rows of small numbers.
use ebo_core::Iri;
use ebo_syntax::TextRange;
use indexmap::{Equivalent, IndexSet};
use oxrdf::{Term, TermRef};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

/// The numbers of a subject, a predicate and an object. They stay valid for
/// all graphs made by editing the graph that gave them out.
pub type Row = [u32; 3];

/// One RDF term. A snapshot shares the IRIs of its graph.
#[derive(Clone, Debug)]
pub enum Name {
    Iri(Iri),
    Other(Arc<Term>),
}

impl Name {
    pub fn term(&self) -> TermRef<'_> {
        match self {
            Self::Iri(iri) => iri.as_ref().as_ref().into(),
            Self::Other(term) => term.as_ref().as_ref(),
        }
    }
}

impl From<Term> for Name {
    fn from(term: Term) -> Self {
        match term {
            Term::NamedNode(iri) => Self::Iri(Arc::new(iri)),
            term => Self::Other(Arc::new(term)),
        }
    }
}

impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.term().hash(state);
    }
}
impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.term() == other.term()
    }
}
impl Eq for Name {}

struct Lookup<'a>(TermRef<'a>);
impl Hash for Lookup<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
impl Equivalent<Name> for Lookup<'_> {
    fn equivalent(&self, name: &Name) -> bool {
        self.0 == name.term()
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Names(IndexSet<Name>);

impl Names {
    pub fn find(&self, term: TermRef<'_>) -> Option<u32> {
        self.0.get_index_of(&Lookup(term)).map(|i| i as u32)
    }
    pub fn add(&mut self, name: Name) -> u32 {
        u32::try_from(self.0.insert_full(name).0).expect("fewer than 2^32 names")
    }
    /// Allocate the term only if it is new.
    pub fn intern(&mut self, term: Term) -> u32 {
        match self.find(term.as_ref()) {
            Some(id) => id,
            None => self.add(term.into()),
        }
    }
    pub fn get(&self, id: u32) -> &Name {
        &self.0[id as usize]
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// The source ranges of one assertion. Nearly all have one range or none.
#[derive(Clone, Default, Debug)]
pub(crate) enum Ranges {
    #[default]
    None,
    One(TextRange),
    Many(Box<[TextRange]>),
}

impl Ranges {
    pub fn as_slice(&self) -> &[TextRange] {
        match self {
            Self::None => &[],
            Self::One(range) => std::slice::from_ref(range),
            Self::Many(ranges) => ranges,
        }
    }
    pub fn extend(&mut self, more: &[TextRange]) {
        *self = match (self.as_slice(), more) {
            (_, []) => return,
            ([], [one]) => Self::One(*one),
            (old, more) => Self::Many([old, more].concat().into()),
        };
    }
}
