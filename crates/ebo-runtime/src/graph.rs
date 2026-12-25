use ebo_core::{Ground, Iri};
use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use std::{
    collections::{HashMap, hash_map::Entry},
    hash::{BuildHasherDefault, Hash, Hasher},
    rc::Rc,
    sync::{Arc, OnceLock},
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

#[derive(Clone, Debug, Default)]
pub(crate) struct Terms {
    /// The terms of the view that a revision started from. It has no base.
    base: Option<Arc<Terms>>,
    /// The terms that are not in the base, numbered after it.
    ids: HashMap<Ground, Id>,
    names: Vec<Ground>,
}

impl Terms {
    pub fn intern(&mut self, node: NamedNode) -> Id {
        self.add(Ground::Iri(Arc::new(node)))
    }
    pub(crate) fn add(&mut self, value: Ground) -> Id {
        if let Some(id) = self.lookup(&value) {
            return id;
        }
        let id = Id::try_from(self.len()).expect("fewer than 2^32 terms");
        self.names.push(value.clone());
        self.ids.insert(value, id);
        id
    }
    pub fn id(&self, iri: &Iri) -> Option<Id> {
        self.lookup(&Ground::Iri(iri.clone()))
    }
    pub fn lookup(&self, term: &Ground) -> Option<Id> {
        let based = || self.base.as_ref()?.ids.get(term);
        self.ids.get(term).or_else(based).copied()
    }
    pub fn len(&self) -> usize {
        self.base.as_ref().map_or(0, |base| base.names.len()) + self.names.len()
    }
    pub fn value(&self, id: Id) -> &Ground {
        let mut at = id as usize;
        if let Some(base) = &self.base {
            match at.checked_sub(base.names.len()) {
                Some(own) => at = own,
                None => return &base.names[at],
            }
        }
        &self.names[at]
    }
    /// Terms that share these, so that more can be added without copying them.
    pub fn revision(self: &Arc<Self>) -> Self {
        match self.base {
            Some(_) => (**self).clone(),
            None => Self {
                base: Some(self.clone()),
                ..Self::default()
            },
        }
    }
    /// The distinct terms among `cells` in order. Each cell is replaced by
    /// the position of its term, so numbers compare like the terms.
    pub fn dictionary(&self, cells: &mut [Id]) -> Rc<[Ground]> {
        let mut seen = vec![false; self.len()];
        let mut used = Vec::new();
        for &mut cell in &mut *cells {
            if !std::mem::replace(&mut seen[cell as usize], true) {
                used.push(cell);
            }
        }
        used.sort_unstable_by(|&a, &b| self.value(a).cmp(self.value(b)));
        let mut place = vec![0; self.len()];
        for (i, &id) in used.iter().enumerate() {
            place[id as usize] = i as Id;
        }
        cells
            .iter_mut()
            .for_each(|cell| *cell = place[*cell as usize]);
        used.iter().map(|&id| self.value(id).clone()).collect()
    }
    pub fn name(&self, id: Id) -> &Iri {
        let Ground::Iri(iri) = self.value(id) else {
            unreachable!("M1 graphs only contain IRIs")
        };
        iri
    }
}

pub(crate) enum Support {
    Asserted(Vec<usize>),
    // A materialized view owns the arena with this fact and its premises.
    Fact(u32),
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

/// The part of a pool that belongs to one bucket.
#[derive(Clone, Copy, Default)]
struct Span {
    start: u32,
    len: u32,
    room: u32,
}

/// Rows grouped by a key, in insertion order. All buckets share one pool.
struct Buckets<K> {
    spans: Map<K, Span>,
    pool: Vec<Edge>,
}

impl<K: Copy + Eq + Hash> Buckets<K> {
    fn new(edges: &[Edge], key: impl Fn(&Triple) -> K) -> Self {
        let mut spans = Map::<K, Span>::default();
        for edge in edges {
            spans.entry(key(&edge.row)).or_default().room += 1;
        }
        spans.shrink_to_fit();
        let blank = Edge {
            row: [0; 3],
            entry: 0,
        };
        let mut pool = vec![blank; edges.len()];
        let mut end = 0;
        for edge in edges {
            let span = spans.get_mut(&key(&edge.row)).expect("counted key");
            if span.len == 0 {
                span.start = end;
                end += span.room;
            }
            pool[(span.start + span.len) as usize] = *edge;
            span.len += 1;
        }
        Self { spans, pool }
    }

    /// A full bucket moves to the end of the pool and doubles its room.
    fn push(&mut self, key: K, edge: Edge) {
        let span = self.spans.entry(key).or_default();
        if span.len == span.room {
            let old = span.start as usize..(span.start + span.len) as usize;
            let room = (2 * span.len).max(2);
            span.start = u32::try_from(self.pool.len()).expect("fewer than 2^32 rows");
            span.room = room;
            self.pool.extend_from_within(old);
            self.pool.resize((span.start + room) as usize, edge);
        }
        self.pool[(span.start + span.len) as usize] = edge;
        span.len += 1;
    }

    fn get(&self, key: K) -> &[Edge] {
        let span = self.spans.get(&key).copied().unwrap_or_default();
        &self.pool[span.start as usize..][..span.len as usize]
    }
}

/// Rows with their hash buckets. It grows and never loses a row.
#[derive(Default)]
struct Flat {
    edges: Vec<Edge>,
    /// Empty while every row is the fact with its own number.
    supports: Vec<Support>,
    /// The place of each row in `edges`.
    ids: Map<Triple, u32>,
    // Built when a search first needs them.
    predicate: OnceLock<Buckets<Id>>,
    outgoing: OnceLock<Buckets<(Id, Id)>>,
    incoming: OnceLock<Buckets<(Id, Id)>>,
}

impl Flat {
    /// Add a row that is not here yet.
    fn push(&mut self, row: Triple, entry: u32) {
        let id = u32::try_from(self.edges.len()).expect("fewer than 2^32 facts");
        self.ids.insert(row, id);
        self.link(row, entry);
    }

    /// Put a row whose place is noted into the edges and buckets.
    #[inline]
    fn link(&mut self, row: Triple, entry: u32) {
        let edge = Edge { row, entry };
        self.edges.push(edge);
        let [s, p, o] = row;
        if let Some(buckets) = self.predicate.get_mut() {
            buckets.push(p, edge);
        }
        if let Some(buckets) = self.outgoing.get_mut() {
            buckets.push((s, p), edge);
        }
        if let Some(buckets) = self.incoming.get_mut() {
            buckets.push((p, o), edge);
        }
    }

    fn edge(&self, row: &Triple) -> Option<&Edge> {
        self.ids.get(row).map(|&id| &self.edges[id as usize])
    }

    fn bucket(&self, s: Option<Id>, p: Id, o: Option<Id>) -> &[Edge] {
        match (s, o) {
            (Some(a), Some(b)) => self
                .edge(&[a, p, b])
                .map_or(&[], |edge| std::slice::from_ref(edge)),
            (Some(a), None) => self
                .outgoing
                .get_or_init(|| Buckets::new(&self.edges, |&[s, p, _]| (s, p)))
                .get((a, p)),
            (None, Some(b)) => self
                .incoming
                .get_or_init(|| Buckets::new(&self.edges, |&[_, p, o]| (p, o)))
                .get((p, b)),
            (None, None) => self
                .predicate
                .get_or_init(|| Buckets::new(&self.edges, |&[_, p, _]| p))
                .get(p),
        }
    }
}

/// How one revision differs from the rows it shares. An edit copies this, so
/// a view is built whole again before it grows large.
#[derive(Default)]
struct Patch {
    /// Rows after the shared ones, in the order they were added.
    added: Flat,
    /// Shared rows that this revision lacks, and their numbers in order.
    gone: Flat,
    numbers: Vec<u32>,
}

/// The rows of one bucket: shared ones, without those that are gone, and
/// then added ones.
#[derive(Clone, Copy, Default)]
pub(crate) struct Bucket<'a> {
    shared: &'a [Edge],
    added: &'a [Edge],
    gone: &'a [u32],
    len: usize,
}

impl<'a> Bucket<'a> {
    fn whole(shared: &'a [Edge]) -> Self {
        Self {
            shared,
            len: shared.len(),
            ..Self::default()
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    /// The rows of a bucket of a graph that was built whole.
    pub fn slice(&self) -> &'a [Edge] {
        debug_assert!(self.added.is_empty() && self.gone.is_empty());
        self.shared
    }
    pub fn iter(&self) -> Edges<'a> {
        Edges {
            now: self.shared.iter(),
            added: self.added,
            gone: self.gone,
        }
    }
    /// Cut into pieces of at most `grain` rows that give the same rows in the
    /// same order. Their lengths only bound what they give.
    pub fn pieces(self, grain: usize) -> impl Iterator<Item = Bucket<'a>> {
        let shared = self.shared.chunks(grain).map(move |shared| Bucket {
            shared,
            added: &[],
            gone: self.gone,
            len: shared.len(),
        });
        shared.chain(self.added.chunks(grain).map(Bucket::whole))
    }
}

pub(crate) struct Edges<'a> {
    now: std::slice::Iter<'a, Edge>,
    added: &'a [Edge],
    gone: &'a [u32],
}

impl<'a> Iterator for Edges<'a> {
    type Item = &'a Edge;
    #[inline]
    fn next(&mut self) -> Option<&'a Edge> {
        match self.now.next() {
            Some(edge) if self.gone.is_empty() => Some(edge),
            edge => self.revised(edge),
        }
    }
}

impl<'a> Edges<'a> {
    /// The next row of a revision, or the end of a bucket.
    #[inline(never)]
    fn revised(&mut self, mut edge: Option<&'a Edge>) -> Option<&'a Edge> {
        loop {
            match edge {
                // An added row never has the number of one that is gone.
                Some(edge) if self.gone.binary_search(&edge.entry).is_err() => return Some(edge),
                Some(_) => (),
                None if self.added.is_empty() => return None,
                None => self.now = std::mem::take(&mut self.added).iter(),
            }
            edge = self.now.next();
        }
    }
}

/// The rows of a graph. Revisions share all but their edits.
#[derive(Default)]
pub(crate) struct Index {
    flat: Arc<Flat>,
    patch: Option<Box<Patch>>,
}

impl Index {
    /// Only for a graph that is being built.
    pub fn insert(&mut self, row: Triple, support: Support) {
        debug_assert!(self.patch.is_none());
        let flat = Arc::get_mut(&mut self.flat).expect("a graph being built");
        match flat.ids.entry(row) {
            Entry::Occupied(entry) => {
                // All assertions are admitted before any derivation.
                if let (Support::Asserted(old), Support::Asserted(more)) =
                    (&mut flat.supports[*entry.get() as usize], support)
                {
                    old.extend(more);
                }
            }
            Entry::Vacant(place) => {
                let id = u32::try_from(flat.edges.len()).expect("fewer than 2^32 facts");
                place.insert(id);
                let plain = matches!(support, Support::Fact(fact) if fact == id);
                if !plain || !flat.supports.is_empty() {
                    let known = flat.supports.len() as u32;
                    flat.supports.extend((known..id).map(Support::Fact));
                    flat.supports.push(support);
                }
                flat.link(row, id);
            }
        }
    }

    /// This index without `removed` and with `added` at the end, sharing what
    /// did not change. Every removed row is here and no added one is. Nothing
    /// if the edits since the shared rows were built have grown too large.
    pub fn revised(&self, removed: &[Triple], added: &[Triple]) -> Option<Self> {
        if !self.flat.supports.is_empty() {
            return None;
        }
        let shared = self.flat.edges.len();
        let (mut numbers, mut more) = match &self.patch {
            Some(patch) => (
                patch.numbers.clone(),
                patch.added.edges.iter().map(|edge| edge.row).collect(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        for row in removed {
            if let Some(at) = more.iter().position(|added| added == row) {
                more.remove(at);
            } else {
                numbers.push(self.flat.edge(row)?.entry);
            }
        }
        more.extend_from_slice(added);
        if numbers.len() + more.len() > 16 + 2 * shared.isqrt() {
            return None;
        }
        numbers.sort_unstable();
        let mut patch = Patch::default();
        for &number in &numbers {
            patch
                .gone
                .push(self.flat.edges[number as usize].row, number);
        }
        for (place, row) in more.into_iter().enumerate() {
            patch.added.push(row, u32::try_from(shared + place).ok()?);
        }
        patch.numbers = numbers;
        Some(Self {
            flat: self.flat.clone(),
            patch: Some(Box::new(patch)),
        })
    }

    pub fn edge(&self, row: &Triple) -> Option<&Edge> {
        if let Some(patch) = &self.patch {
            if let Some(edge) = patch.added.edge(row) {
                return Some(edge);
            }
            if patch.gone.ids.contains_key(row) {
                return None;
            }
        }
        self.flat.edge(row)
    }

    pub fn support(&self, row: &Triple) -> Option<&Support> {
        self.edge(row).map(|edge| self.source(edge))
    }

    /// Only for a graph that was built whole.
    pub fn source(&self, edge: &Edge) -> &Support {
        &self.flat.supports[edge.entry as usize]
    }

    /// The fact number of a row in a materialized view.
    pub fn fact(&self, edge: &Edge) -> usize {
        self.number(edge.entry) as usize
    }

    pub fn number(&self, entry: u32) -> u32 {
        if let Some(patch) = &self.patch {
            return entry - patch.numbers.partition_point(|&gone| gone < entry) as u32;
        }
        match self.flat.supports.get(entry as usize) {
            None => entry,
            Some(Support::Fact(id)) => *id,
            Some(Support::Asserted(ids)) => ids[0] as u32,
            Some(_) => unreachable!("streaming class paths do not occur in materialized views"),
        }
    }

    /// Whether this is no revision of another index.
    pub fn is_whole(&self) -> bool {
        self.patch.is_none()
    }

    /// `bucket` for an index that is whole.
    pub fn whole(&self, s: Option<Id>, p: Id, o: Option<Id>) -> &[Edge] {
        debug_assert!(self.is_whole());
        self.flat.bucket(s, p, o)
    }

    pub fn bucket(&self, s: Option<Id>, p: Id, o: Option<Id>) -> Bucket<'_> {
        let shared = self.flat.bucket(s, p, o);
        let Some(patch) = &self.patch else {
            return Bucket::whole(shared);
        };
        let added = patch.added.bucket(s, p, o);
        let gone = patch.gone.bucket(s, p, o).len();
        // A bucket that lost nothing need not look for what is gone.
        let numbers: &[u32] = if gone == 0 { &[] } else { &patch.numbers };
        Bucket {
            shared,
            added,
            gone: numbers,
            // A lookup of one row can find it gone and added again.
            len: shared.len() + added.len() - gone,
        }
    }
}

pub(crate) struct Graph {
    pub terms: Arc<Terms>,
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
            terms: Arc::new(terms),
            rdf_type,
            subclass,
            occurrences: Vec::new(),
            index: Index::default(),
        }
    }

    pub fn add(&mut self, triple: oxrdf::Triple) {
        let terms = Arc::make_mut(&mut self.terms);
        let row = [
            terms.add(Term::from(triple.subject).into()),
            terms.intern(triple.predicate),
            terms.add(triple.object.into()),
        ];
        let support = Support::Asserted(vec![self.occurrences.len()]);
        self.index.insert(row, support);
        self.occurrences.push(row);
    }

    /// Terms are shared with the evidence once a view is complete.
    pub fn term(&mut self, value: Ground) -> Id {
        Arc::make_mut(&mut self.terms).add(value)
    }

    pub fn occurrence(&self, index: usize) -> Option<[&Iri; 3]> {
        self.occurrences
            .get(index)
            .map(|row| row.map(|id| self.terms.name(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_built_early_equals_one_built_late() {
        let rows = (0..500u32).map(|i| [i % 7, i % 3, i]);
        let (mut early, mut late) = (Index::default(), Index::default());
        for (fact, row) in (0..).zip(rows) {
            early.insert(row, Support::Fact(fact));
            late.insert(row, Support::Fact(fact));
            early.bucket(None, 0, None);
            early.bucket(Some(0), 0, None);
            early.bucket(None, 0, Some(0));
        }
        let list = |index: &Index, s, p, o| -> Vec<Triple> {
            index.bucket(s, p, o).iter().map(|edge| edge.row).collect()
        };
        for p in 0..4 {
            for (s, o) in [
                (None, None),
                (Some(5), None),
                (None, Some(9)),
                (Some(2), Some(9)),
            ] {
                assert_eq!(list(&early, s, p, o), list(&late, s, p, o));
            }
        }
        assert_eq!(list(&late, Some(5), 1, None)[..2], [[5, 1, 19], [5, 1, 40]]);
    }

    #[test]
    fn a_fact_can_have_another_number_than_its_row() {
        let mut index = Index::default();
        for (row, fact) in [([0, 1, 2], 0), ([3, 1, 2], 4), ([5, 1, 2], 2)] {
            index.insert(row, Support::Fact(fact));
        }
        let facts = |index: &Index| -> Vec<_> {
            index
                .bucket(None, 1, None)
                .iter()
                .map(|e| index.fact(e))
                .collect()
        };
        assert_eq!(facts(&index), [0, 4, 2]);
    }
}
