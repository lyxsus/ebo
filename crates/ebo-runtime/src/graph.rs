mod order;
use ebo_core::{Ground, Iri};
pub(crate) use order::Order;
use oxrdf::{
    NamedNode, NamedOrBlankNode, Term,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use rpds::{HashTrieMapSync, HashTrieSetSync, RedBlackTreeMapSync};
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
    /// Filled only when building the initial dense dictionary.
    ids: HashMap<Ground, Id>,
    names: Vec<Ground>,
    edits: Option<Box<TermEdits>>,
}

#[derive(Clone, Debug)]
struct TermEdits {
    /// Base IDs are permanent, including the graph's built-in predicates.
    base: Arc<Terms>,
    ids: rpds::HashTrieMapSync<Ground, Id>,
    /// Extra IDs count occurrences across all three positions of live rows.
    slots: rpds::VectorSync<Option<(Ground, u64)>>,
    free: rpds::StackSync<Id>,
}

impl Terms {
    pub fn intern(&mut self, node: NamedNode) -> Id {
        self.add(Ground::Iri(Arc::new(node)))
    }
    pub(crate) fn add(&mut self, value: Ground) -> Id {
        if let Some(edits) = &mut self.edits {
            if let Some(&id) = edits.base.ids.get(&value) {
                return id;
            }
            let start = edits.base.names.len();
            if let Some(&id) = edits.ids.get(&value) {
                let slot = &mut edits.slots[id as usize - start];
                slot.as_mut().expect("live term").1 += 1;
                return id;
            }
            let slot = Some((value.clone(), 1));
            let id = if let Some(&id) = edits.free.peek() {
                edits.free.pop_mut();
                edits.slots[id as usize - start] = slot;
                id
            } else {
                let id = Id::try_from(start + edits.slots.len()).expect("fewer than 2^32 terms");
                edits.slots.push_back_mut(slot);
                id
            };
            edits.ids.insert_mut(value, id);
            return id;
        }
        if let Some(&id) = self.ids.get(&value) {
            return id;
        }
        let id = Id::try_from(self.names.len()).expect("fewer than 2^32 terms");
        self.names.push(value.clone());
        self.ids.insert(value, id);
        id
    }
    /// Retire one occurrence in this revision. Other forks still own their
    /// original slot and reverse mapping when this ID is reused.
    pub(crate) fn remove(&mut self, id: Id) {
        let edits = self.edits.as_mut().expect("removals require a revision");
        let Some(at) = (id as usize).checked_sub(edits.base.names.len()) else {
            return;
        };
        let slot = &mut edits.slots[at];
        let (term, count) = slot.as_mut().expect("live term");
        *count -= 1;
        if *count == 0 {
            edits.ids.remove_mut(term);
            *slot = None;
            edits.free.push_mut(id);
        }
    }
    pub fn id(&self, iri: &Iri) -> Option<Id> {
        self.lookup(&Ground::Iri(iri.clone()))
    }
    pub fn lookup(&self, term: &Ground) -> Option<Id> {
        match &self.edits {
            Some(edits) => edits.base.ids.get(term).or_else(|| edits.ids.get(term)),
            None => self.ids.get(term),
        }
        .copied()
    }
    /// Capacity including vacant slots, for arrays indexed by term ID.
    pub fn len(&self) -> usize {
        self.edits.as_ref().map_or(self.names.len(), |edits| {
            edits.base.names.len() + edits.slots.len()
        })
    }
    pub fn value(&self, id: Id) -> &Ground {
        let at = id as usize;
        let Some(edits) = &self.edits else {
            return &self.names[at];
        };
        match at.checked_sub(edits.base.names.len()) {
            None => &edits.base.names[at],
            Some(slot) => &edits.slots[slot].as_ref().expect("live term").0,
        }
    }
    /// Terms that share these, so that more can be added without copying them.
    pub fn revision(self: &Arc<Self>) -> Self {
        match &self.edits {
            Some(_) => (**self).clone(),
            None => Self {
                edits: Some(Box::new(TermEdits {
                    base: self.clone(),
                    ids: Default::default(),
                    slots: Default::default(),
                    free: Default::default(),
                })),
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

/// The same three keys as the shared pools. Queries with both endpoints
/// bound can look up the triple directly.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Predicate(Id),
    Outgoing(Id, Id),
    Incoming(Id, Id),
}
impl Key {
    fn of([s, p, o]: Triple) -> [Self; 3] {
        [
            Self::Predicate(p),
            Self::Outgoing(s, p),
            Self::Incoming(p, o),
        ]
    }
}

type Tail = RedBlackTreeMapSync<u32, Edge>;

#[derive(Clone, Default)]
struct Changes {
    removed: usize,
    added: Tail,
}

#[derive(Clone)]
struct Patch {
    order: Order,
    gone: HashTrieSetSync<u32>,
    added: HashTrieMapSync<Triple, Edge>,
    buckets: HashTrieMapSync<Key, Changes>,
}

impl Patch {
    fn new(shared: usize) -> Self {
        Self {
            order: Order::new(shared),
            gone: Default::default(),
            added: Default::default(),
            buckets: Default::default(),
        }
    }
    fn change(&mut self, row: Triple, edit: impl Fn(&mut Changes)) {
        for key in Key::of(row) {
            let mut changes = self.buckets.get(&key).cloned().unwrap_or_default();
            edit(&mut changes);
            if changes.removed == 0 && changes.added.is_empty() {
                self.buckets.remove_mut(&key);
            } else {
                self.buckets.insert_mut(key, changes);
            }
        }
    }
}

/// A revision borrows the original pool and the ordered tail. A shared
/// row removed and then reinserted has a new entry at the end.
#[derive(Clone, Copy, Default)]
pub(crate) struct Bucket<'a> {
    shared: &'a [Edge],
    added: Option<&'a Tail>,
    gone: Option<&'a HashTrieSetSync<u32>>,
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
    pub fn slice(&self) -> &'a [Edge] {
        debug_assert!(self.added.is_none() && self.gone.is_none());
        self.shared
    }
    pub fn iter(&self) -> Edges<'a> {
        Edges {
            shared: self.shared.iter(),
            added: self.added.map(IntoIterator::into_iter),
            gone: self.gone,
        }
    }
    /// Split the shared span for parallel search. The ordered tail follows
    /// once, even when no shared rows survived.
    pub fn pieces(self, grain: usize) -> impl Iterator<Item = Bucket<'a>> {
        let shared = self.shared.chunks(grain).map(move |shared| Bucket {
            shared,
            gone: self.gone,
            len: shared.len(),
            added: None,
        });
        shared.chain(self.added.map(|added| Bucket {
            added: Some(added),
            len: added.size(),
            ..Self::default()
        }))
    }
}

pub(crate) struct Edges<'a> {
    shared: std::slice::Iter<'a, Edge>,
    added: Option<<&'a Tail as IntoIterator>::IntoIter>,
    gone: Option<&'a HashTrieSetSync<u32>>,
}

impl<'a> Iterator for Edges<'a> {
    type Item = &'a Edge;
    #[inline]
    fn next(&mut self) -> Option<&'a Edge> {
        for edge in self.shared.by_ref() {
            if self.gone.is_none_or(|gone| !gone.contains(&edge.entry)) {
                return Some(edge);
            }
        }
        self.added.as_mut()?.next().map(|(_, edge)| edge)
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

    /// Share both the base and unchanged paths through the edits. Keep
    /// stable entries in buckets and translate to dense fact IDs on demand.
    pub fn revised(&self, removed: &[Triple], added: &[Triple]) -> Option<Self> {
        if !self.flat.supports.is_empty() {
            return None;
        }
        let mut patch = self
            .patch
            .as_deref()
            .cloned()
            .unwrap_or_else(|| Patch::new(self.flat.edges.len()));
        for row in removed {
            let entry = self.edge(row)?.entry;
            patch.order.remove(entry);
            if patch.added.remove_mut(row) {
                patch.change(*row, |bucket| {
                    bucket.added.remove_mut(&entry);
                });
            } else {
                patch.gone.insert_mut(entry);
                patch.change(*row, |bucket| bucket.removed += 1);
            }
        }
        for &row in added {
            let entry = patch.order.append(row)?;
            let edge = Edge { row, entry };
            patch.added.insert_mut(row, edge);
            patch.change(row, |bucket| bucket.added.insert_mut(entry, edge));
        }
        Some(Self {
            flat: self.flat.clone(),
            patch: Some(Box::new(patch)),
        })
    }
    pub fn order(&self) -> &Order {
        &self.patch.as_ref().expect("revised index").order
    }
    pub fn edge(&self, row: &Triple) -> Option<&Edge> {
        if let Some(patch) = &self.patch {
            if let Some(edge) = patch.added.get(row) {
                return Some(edge);
            }
            return self
                .flat
                .edge(row)
                .filter(|edge| !patch.gone.contains(&edge.entry));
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
            return patch.order.number(entry);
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
        let Some(patch) = &self.patch else {
            return Bucket::whole(self.flat.bucket(s, p, o));
        };
        let key = match (s, o) {
            (Some(s), Some(o)) => {
                return Bucket::whole(self.edge(&[s, p, o]).map_or(&[], std::slice::from_ref));
            }
            (Some(s), None) => Key::Outgoing(s, p),
            (None, Some(o)) => Key::Incoming(p, o),
            (None, None) => Key::Predicate(p),
        };
        let shared = self.flat.bucket(s, p, o);
        let Some(changes) = patch.buckets.get(&key) else {
            return Bucket::whole(shared);
        };
        Bucket {
            shared,
            added: (!changes.added.is_empty()).then_some(&changes.added),
            gone: (changes.removed > 0).then_some(&patch.gone),
            len: shared.len() - changes.removed + changes.added.size(),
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
    fn long_revisions_keep_the_original_index_and_ordered_buckets() {
        let mut root = Index::default();
        for i in 0..40_000 {
            root.insert([i, 1, 2], Support::Fact(i));
        }
        let mut last = root.revised(&[], &[]).unwrap();
        for i in 0..1000 {
            last = last.revised(&[[i, 1, 2]], &[[i + 40_000, 1, 2]]).unwrap();
            assert!(Arc::ptr_eq(&last.flat, &root.flat));
        }
        let bucket = last.bucket(None, 1, Some(2));
        assert_eq!(bucket.len(), 40_000);
        let entries = bucket.pieces(137).flat_map(|piece| piece.iter());
        let mut seen = 0;
        for (n, edge) in entries.enumerate() {
            assert_eq!(edge.row, [n as u32 + 1000, 1, 2]);
            assert_eq!(last.fact(edge), n);
            seen += 1;
        }
        assert_eq!(seen, bucket.len());
        assert_eq!(root.bucket(Some(0), 1, None).len(), 1);
        assert_eq!(last.bucket(Some(0), 1, None).len(), 0);
        let fork = last.revised(&[[40_000, 1, 2]], &[[0, 1, 2]]).unwrap();
        assert_eq!(fork.fact(fork.edge(&[0, 1, 2]).unwrap()), 39_999);
        assert_eq!(last.fact(last.edge(&[40_000, 1, 2]).unwrap()), 39_000);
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
