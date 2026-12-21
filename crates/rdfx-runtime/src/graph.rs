use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use rdfx_core::Iri;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

// Integer term identities never leave this snapshot.
pub(crate) type Id = usize;
pub(crate) type Triple = [Id; 3];

#[derive(Default)]
pub(crate) struct Terms {
    ids: HashMap<Iri, Id>,
    names: Vec<Iri>,
}

impl Terms {
    pub fn intern(&mut self, node: NamedNode) -> Id {
        if let Some(&id) = self.ids.get(&node) {
            return id;
        }
        let iri = Arc::new(node);
        let id = self.names.len();
        self.names.push(iri.clone());
        self.ids.insert(iri, id);
        id
    }

    pub fn id(&self, iri: &Iri) -> Option<Id> {
        self.ids.get(iri).copied()
    }

    pub fn name(&self, id: Id) -> &Iri {
        &self.names[id]
    }
}

pub(crate) enum Support {
    Asserted(Vec<usize>),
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
        let mut terms = Terms::default();
        let rdf_type = terms.intern(rdf::TYPE.into_owned());
        let subclass = terms.intern(rdfs::SUB_CLASS_OF.into_owned());
        let mut occurrences = Vec::new();
        let mut index = Index::default();
        for event in TurtleParser::new().for_slice(bytes) {
            let triple = event.map_err(|e| format!("invalid Turtle ({e})"))?;
            let (NamedOrBlankNode::NamedNode(s), Term::NamedNode(o)) =
                (triple.subject, triple.object)
            else {
                return Err(format!(
                    "M1 requires IRI terms at Turtle assertion #{}",
                    occurrences.len() + 1
                ));
            };
            let row = [
                terms.intern(s),
                terms.intern(triple.predicate),
                terms.intern(o),
            ];
            index.insert(row, Support::Asserted(vec![occurrences.len()]));
            occurrences.push(row);
        }
        Ok(Self {
            terms,
            occurrences,
            index,
            rdf_type,
            subclass,
        })
    }

    pub fn occurrence(&self, index: usize) -> Option<[&Iri; 3]> {
        self.occurrences
            .get(index)
            .map(|row| row.map(|id| self.terms.name(id)))
    }
}
