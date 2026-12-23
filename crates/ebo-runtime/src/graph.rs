use ebo_core::{Ground, Iri};
use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use std::{
    collections::{HashMap, hash_map::Entry},
    hash::{BuildHasherDefault, Hasher},
    rc::Rc,
    sync::Arc,
};

// Integer term identities never leave this snapshot. Four bytes per term
// keep an indexed fact within one 16-byte entry.
pub(crate) type Id = u32;
pub(crate) type Triple = [Id; 3];

/// Mix small dense numbers. They come from this process, never from input,
/// so the maps below need no protection against chosen keys.
#[derive(Default, Clone, Copy)]
pub(crate) struct Mixer(u64);
impl Hasher for Mixer {
    fn finish(&self) -> u64 {
        // The table takes its bucket from the low bits.
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u32(b.into());
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(n)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u32(n as u32);
    }
}
pub(crate) type Map<K, V> = HashMap<K, V, BuildHasherDefault<Mixer>>;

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
        let id = Id::try_from(self.names.len()).expect("fewer than 2^32 terms");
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
        &self.names[id as usize]
    }
    /// The distinct terms among `cells` in order. Each cell is replaced by
    /// the position of its term, so numbers compare like the terms.
    pub fn dictionary(&self, cells: &mut [Id]) -> Rc<[Ground]> {
        let mut seen = vec![false; self.names.len()];
        let mut used = Vec::new();
        for &mut cell in &mut *cells {
            if !std::mem::replace(&mut seen[cell as usize], true) {
                used.push(cell);
            }
        }
        used.sort_unstable_by(|&a, &b| self.value(a).cmp(self.value(b)));
        let mut place = vec![0; self.names.len()];
        for (i, &id) in used.iter().enumerate() {
            place[id as usize] = i as Id;
        }
        cells
            .iter_mut()
            .for_each(|cell| *cell = place[*cell as usize]);
        used.iter().map(|&id| self.value(id).clone()).collect()
    }
    pub fn name(&self, id: Id) -> &Iri {
        let Ground::Iri(iri) = &self.names[id as usize] else {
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

/// One indexed row. Buckets hold copies, so a join reads them in sequence.
#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub row: Triple,
    pub entry: u32,
}

#[derive(Default)]
pub(crate) struct Index {
    edges: Vec<Edge>,
    supports: Vec<Support>,
    ids: Map<Triple, u32>,
    predicate: Map<Id, Vec<Edge>>,
    outgoing: Map<(Id, Id), Vec<Edge>>,
    incoming: Map<(Id, Id), Vec<Edge>>,
}

impl Index {
    pub fn insert(&mut self, row: Triple, support: Support) {
        match self.ids.entry(row) {
            Entry::Occupied(entry) => {
                // All assertions are admitted before any derivation.
                if let (Support::Asserted(old), Support::Asserted(more)) =
                    (&mut self.supports[*entry.get() as usize], support)
                {
                    old.extend(more);
                }
            }
            Entry::Vacant(entry) => {
                let id = u32::try_from(self.edges.len()).expect("fewer than 2^32 facts");
                entry.insert(id);
                let edge = Edge { row, entry: id };
                self.edges.push(edge);
                self.supports.push(support);
                let [s, p, o] = row;
                self.predicate.entry(p).or_default().push(edge);
                self.outgoing.entry((s, p)).or_default().push(edge);
                self.incoming.entry((p, o)).or_default().push(edge);
            }
        }
    }

    pub fn edge(&self, row: &Triple) -> Option<&Edge> {
        self.ids.get(row).map(|&id| &self.edges[id as usize])
    }

    pub fn support(&self, row: &Triple) -> Option<&Support> {
        self.edge(row).map(|edge| self.source(edge))
    }

    pub fn source(&self, edge: &Edge) -> &Support {
        &self.supports[edge.entry as usize]
    }

    /// The fact number of a row in a materialized view.
    pub fn fact(&self, edge: &Edge) -> usize {
        self.number(edge.entry) as usize
    }

    pub fn number(&self, entry: u32) -> u32 {
        match &self.supports[entry as usize] {
            Support::Asserted(ids) => ids[0] as u32,
            Support::Derived(id) => *id as u32,
            _ => unreachable!("streaming class paths do not occur in materialized views"),
        }
    }

    pub fn bucket(&self, s: Option<Id>, p: Id, o: Option<Id>) -> &[Edge] {
        match (s, o) {
            (Some(a), Some(b)) => self.edge(&[a, p, b]).map(std::slice::from_ref),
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
