use ebo_core::{Ground, Iri};
use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

// Integer term identities never leave this snapshot.
pub(crate) type Id = usize;
pub(crate) type Triple = [Id; 3];

#[derive(Default)]
pub(crate) struct Terms {
    ids: HashMap<Ground, Id>,
    names: Vec<Ground>,
}

impl Terms {
    pub fn intern(&mut self, node: NamedNode) -> Id {
        self.add(Ground::Iri(Arc::new(node)))
    }
    pub(crate) fn add(&mut self, value: Ground) -> Id {
        if let Some(&id) = self.ids.get(&value) {
            return id;
        }
        let id = self.names.len();
        self.names.push(value.clone());
        self.ids.insert(value, id);
        id
    }
    pub fn id(&self, iri: &Iri) -> Option<Id> {
        self.ids.get(&Ground::Iri(iri.clone())).copied()
    }
    pub fn lookup(&self, term: &Ground) -> Option<Id> {
        self.ids.get(term).copied()
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn value(&self, id: Id) -> &Ground {
        &self.names[id]
    }
    pub fn name(&self, id: Id) -> &Iri {
        let Ground::Iri(iri) = &self.names[id] else {
            unreachable!("M1 graphs only contain IRIs")
        };
        iri
    }
}

pub(crate) enum Support {
    Asserted(Vec<usize>),
    // A materialized view owns the arena with this fact and its premises.
    Derived(usize),
    // Fixed class. Follow shared successor links from the asserted type.
    FromTarget { first: usize },
    // Variable class. Follow the final edge back to the preceding membership.
    FromSubject { edge: usize },
}

#[derive(Default)]
pub(crate) struct Index {
    supports: HashMap<Triple, Support>,
    predicate: HashMap<Id, Vec<Triple>>,
    outgoing: HashMap<(Id, Id), Vec<Triple>>,
    incoming: HashMap<(Id, Id), Vec<Triple>>,
}

impl Index {
    pub fn insert(&mut self, row: Triple, support: Support) {
        match self.supports.entry(row) {
            Entry::Occupied(mut entry) => {
                // All assertions are admitted before any derivation.
                if let (Support::Asserted(old), Support::Asserted(more)) =
                    (entry.get_mut(), support)
                {
                    old.extend(more);
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(support);
                let [s, p, o] = row;
                self.predicate.entry(p).or_default().push(row);
                self.outgoing.entry((s, p)).or_default().push(row);
                self.incoming.entry((p, o)).or_default().push(row);
            }
        }
    }

    pub fn support(&self, row: &Triple) -> Option<&Support> {
        self.supports.get(row)
    }

    pub fn bucket(&self, s: Option<Id>, p: Id, o: Option<Id>) -> &[Triple] {
        match (s, o) {
            (Some(a), Some(b)) => self
                .supports
                .get_key_value(&[a, p, b])
                .map(|(row, _)| std::slice::from_ref(row)),
            (Some(a), None) => self.outgoing.get(&(a, p)).map(Vec::as_slice),
            (None, Some(b)) => self.incoming.get(&(p, b)).map(Vec::as_slice),
            (None, None) => self.predicate.get(&p).map(Vec::as_slice),
        }
        .unwrap_or_default()
    }
}

pub(crate) struct Graph {
    pub terms: Terms,
    pub occurrences: Vec<Triple>,
    pub index: Index,
    pub rdf_type: Id,
    pub subclass: Id,
}

impl Graph {
    /// No filesystem access or implicit Turtle base. A parse failure drops all
    /// accumulated occurrences before the caller can obtain a snapshot.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut graph = Self::empty();
        for event in TurtleParser::new().for_slice(bytes) {
            let triple = event.map_err(|e| format!("invalid Turtle ({e})"))?;
            if !matches!(triple.subject, NamedOrBlankNode::NamedNode(_))
                || !matches!(triple.object, Term::NamedNode(_))
            {
                return Err(format!(
                    "M1 requires IRI terms at Turtle assertion #{}",
                    graph.occurrences.len() + 1
                ));
            }
            graph.add(triple);
        }
        Ok(graph)
    }

    pub fn empty() -> Self {
        let mut terms = Terms::default();
        let rdf_type = terms.intern(rdf::TYPE.into_owned());
        let subclass = terms.intern(rdfs::SUB_CLASS_OF.into_owned());
        Self {
            terms,
            rdf_type,
            subclass,
            occurrences: Vec::new(),
            index: Index::default(),
        }
    }

    pub fn add(&mut self, triple: oxrdf::Triple) {
        let row = [
            self.terms.add(Term::from(triple.subject).into()),
            self.terms.intern(triple.predicate),
            self.terms.add(triple.object.into()),
        ];
        self.index
            .insert(row, Support::Asserted(vec![self.occurrences.len()]));
        self.occurrences.push(row);
    }

    pub fn occurrence(&self, index: usize) -> Option<[&Iri; 3]> {
        self.occurrences
            .get(index)
            .map(|row| row.map(|id| self.terms.name(id)))
    }
}
