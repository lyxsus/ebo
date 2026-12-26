//! Data-only Ebo. Lower one source into a dataset without resolving imports,
//! executing code or consulting a graph store. Source order guides output,
//! while graph membership and isomorphism ignore order and duplicate assertions.
mod iso;
mod lower;
mod names;
mod write;

pub use lower::literal;
pub use names::{Name, Row};
pub use write::{ExportError, Format, RdfVersion};

use ebo_syntax::{Diagnostic, Entry, Parse, TextRange, parse};
use indexmap::IndexMap;
use names::{Names, Ranges};
use oxrdf::{GraphName, TermRef, Triple, TripleRef};
use rpds::{HashTrieMapSync, RedBlackTreeMapSync, RedBlackTreeSetSync};
use std::sync::OnceLock;
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// Exchange profile for this reader and writer. The host may pin this value
/// without changing the Ebo document or interpreting a comment as metadata.
pub const DATA_PROFILE: &str = "ebo-data/0.2";

/// A set of triples with a separate occurrence list for each assertion.
/// Snapshots share the initial rows and names, even after an edit.
#[derive(Clone, Default, Debug)]
pub struct Graph {
    names: Arc<Names>,
    rows: Arc<IndexMap<Row, Ranges>>,
    version: u64,
    edits: Arc<Edits>,
}

/// The initial contiguous rows stay shared. New rows get monotonically
/// increasing ordinals, so removing and re-adding a row moves it to the end.
/// A repeated assertion can add source ranges without changing its ordinal.
#[derive(Clone, Default, Debug)]
struct Edits {
    removed: RedBlackTreeSetSync<usize>,
    changed: HashTrieMapSync<Row, (usize, Ranges)>,
    appended: RedBlackTreeMapSync<usize, Row>,
    next: usize,
    // Only dense position queries need this. Never index the full base again.
    // A fork must have its own *empty* cell too. A later read of one
    // revision must never initialize its neighbour's positions.
    ranks: OnceLock<Arc<Ranks>>,
}

/// If base positions 2, 3 and 7 disappear, the corresponding gaps in
/// the dense sequence start at 2, 2 and 5. Count the gaps up to a position
/// to find its original ordinal. Space is proportional to the edits.
#[derive(Debug)]
struct Ranks {
    removed: Vec<(usize, usize)>,
    appended: Vec<(usize, Row)>,
}

impl Edits {
    fn ranks(&self) -> &Ranks {
        self.ranks.get_or_init(|| {
            Arc::new(Ranks {
                removed: self
                    .removed
                    .iter()
                    .enumerate()
                    .map(|(rank, &i)| (i, i - rank))
                    .collect(),
                appended: self.appended.iter().map(|(&i, &row)| (i, row)).collect(),
            })
        })
    }
}

impl Graph {
    pub fn triples(&self) -> impl ExactSizeIterator<Item = TripleRef<'_>> {
        self.rows().map(|row| self.triple(row))
    }

    pub fn contains<'a>(&self, triple: impl Into<TripleRef<'a>>) -> bool {
        self.row(triple).is_some()
    }

    /// Source byte ranges of the values that produced this triple. For
    /// generated list cells these point at the corresponding collection items.
    pub fn origins<'a>(&self, triple: impl Into<TripleRef<'a>>) -> &[TextRange] {
        self.row(triple).map_or(&[], |row| self.ranges(row))
    }

    /// All triples as numbers, in the order of `triples`.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = Row> {
        (0..self.len()).map(|i| self.row_at(i).expect("position in graph"))
    }

    /// The row at a dense fact position. Proof readers need random access:
    /// calling nth on a mapped iterator can visit every earlier row.
    pub fn row_at(&self, i: usize) -> Option<Row> {
        let shared = self.rows.len() - self.edits.removed.size();
        if i >= shared {
            return self
                .edits
                .ranks()
                .appended
                .get(i - shared)
                .map(|&(_, row)| row);
        }
        let skipped = if self.edits.removed.is_empty() {
            0
        } else {
            self.edits
                .ranks()
                .removed
                .partition_point(|&(_, gap)| gap <= i)
        };
        self.rows.get_index(i + skipped).map(|(&row, _)| row)
    }

    fn len(&self) -> usize {
        self.rows.len() - self.edits.removed.size() + self.edits.appended.size()
    }

    /// Graphs with the same version have the same rows: a copy keeps the
    /// number, and every change takes a number that no graph had before.
    pub fn version(&self) -> u64 {
        self.version
    }

    fn touch(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.version = NEXT.fetch_add(1, Ordering::Relaxed);
    }

    /// The numbers of a triple that this graph contains.
    pub fn row<'a>(&self, triple: impl Into<TripleRef<'a>>) -> Option<Row> {
        let row = self.find(triple.into())?;
        self.ordinal(row).map(|_| row)
    }

    /// Order within this revision. Ordinals may contain gaps after removal.
    pub fn ordinal(&self, row: Row) -> Option<usize> {
        if let Some((id, _)) = self.edits.changed.get(&row) {
            return Some(*id);
        }
        let id = self.rows.get_index_of(&row)?;
        (!self.edits.removed.contains(&id)).then_some(id)
    }

    /// Dense zero-based position in triples(), including after removals.
    pub fn position(&self, row: Row) -> Option<usize> {
        let ordinal = self.ordinal(row)?;
        let e = &self.edits;
        if e.removed.is_empty() && e.next == e.appended.size() {
            return Some(ordinal);
        }
        let ranks = e.ranks();
        if ordinal < self.rows.len() {
            Some(ordinal - ranks.removed.partition_point(|&(i, _)| i < ordinal))
        } else {
            let i = ranks
                .appended
                .binary_search_by_key(&ordinal, |&(id, _)| id)
                .ok()?;
            Some(self.rows.len() - ranks.removed.len() + i)
        }
    }

    pub fn ranges(&self, row: Row) -> &[TextRange] {
        if let Some((_, ranges)) = self.edits.changed.get(&row) {
            return ranges.as_slice();
        }
        self.rows
            .get_full(&row)
            .filter(|(i, _, _)| !self.edits.removed.contains(i))
            .map_or(&[], |(_, _, ranges)| ranges.as_slice())
    }

    /// The term behind a number in a row of this graph.
    pub fn name(&self, id: u32) -> &Name {
        self.names.get(id)
    }

    /// One more than the largest number in any row.
    pub fn name_count(&self) -> usize {
        self.names.len()
    }

    pub fn triple(&self, [s, p, o]: Row) -> TripleRef<'_> {
        let subject = match self.name(s).term() {
            TermRef::NamedNode(iri) => iri.into(),
            TermRef::BlankNode(blank) => blank.into(),
            _ => unreachable!("a subject is an IRI or a blank node"),
        };
        let TermRef::NamedNode(predicate) = self.name(p).term() else {
            unreachable!("a predicate is an IRI");
        };
        TripleRef {
            subject,
            predicate,
            object: self.name(o).term(),
        }
    }

    fn find(&self, triple: TripleRef<'_>) -> Option<Row> {
        Some([
            self.names.find(triple.subject.into())?,
            self.names.find(triple.predicate.into())?,
            self.names.find(triple.object)?,
        ])
    }

    /// Add one assertion and return the position of its triple.
    fn insert(&mut self, triple: Triple, ranges: &[TextRange]) -> usize {
        self.touch();
        let names = Arc::make_mut(&mut self.names);
        let row = [
            names.intern(triple.subject.into()),
            names.intern(triple.predicate.into()),
            names.intern(triple.object),
        ];
        let entry = Arc::make_mut(&mut self.rows).entry(row);
        let position = entry.index();
        entry.or_default().extend(ranges);
        position
    }

    /// The numbers that this graph uses for the names of `other`.
    fn adopt(&mut self, other: &Self) -> Vec<u32> {
        let mut numbers = vec![u32::MAX; other.names.len()];
        let names = Arc::make_mut(&mut self.names);
        for id in other.rows().flatten() {
            let number = &mut numbers[id as usize];
            if *number == u32::MAX {
                *number = names.add(other.name(id).clone());
            }
        }
        numbers
    }

    fn extend(&mut self, other: &Self) {
        if self.len() == 0 {
            *self = other.clone();
            self.touch();
            return;
        }
        self.touch();
        let numbers = (!Arc::ptr_eq(&self.names, &other.names)).then(|| self.adopt(other));
        for source in other.rows() {
            let row = match &numbers {
                Some(numbers) => source.map(|id| numbers[id as usize]),
                None => source,
            };
            let more = other.ranges(source);
            let existing = self.ordinal(row);
            if existing.is_some() && more.is_empty() {
                continue;
            }
            let mut ranges = Ranges::default();
            if existing.is_some() {
                ranges.extend(self.ranges(row));
            }
            ranges.extend(more);
            let edits = Arc::make_mut(&mut self.edits);
            let ordinal = existing.unwrap_or_else(|| {
                let ordinal = self.rows.len() + edits.next;
                edits.appended.insert_mut(ordinal, row);
                edits.next += 1;
                edits.ranks.take();
                ordinal
            });
            edits.changed.insert_mut(row, (ordinal, ranges));
        }
    }

    fn subtract(&mut self, other: &Self) {
        let mut changed = false;
        for triple in other.triples() {
            let Some(row) = self.find(triple) else {
                continue;
            };
            let Some(id) = self.ordinal(row) else {
                continue;
            };
            let edits = Arc::make_mut(&mut self.edits);
            edits.changed.remove_mut(&row);
            if id < self.rows.len() {
                edits.removed.insert_mut(id);
            } else {
                edits.appended.remove_mut(&id);
            }
            edits.ranks.take();
            changed = true;
        }
        if changed {
            self.touch();
        }
    }

    /// Whether most names belong to triples that were removed.
    pub fn is_sparse(&self) -> bool {
        self.names.len() > 1024 + 8 * self.len()
    }
}

/// A snapshot has exactly one default graph and an explicit named graph
/// catalogue. Cloning keeps blank node identity. Parsing allocates a new scope.
#[derive(Clone, Debug)]
pub struct Dataset {
    graphs: IndexMap<GraphName, Graph>,
    blank_count: OnceLock<usize>,
}

impl Default for Dataset {
    fn default() -> Self {
        Self {
            graphs: IndexMap::from([(GraphName::DefaultGraph, Graph::default())]),
            blank_count: OnceLock::new(),
        }
    }
}

impl Dataset {
    /// Parse one complete Ebo data document in a fresh scope.
    ///
    /// ```
    /// # use ebo_runtime as _; // supplies the parser
    /// use ebo_data::Dataset;
    /// let data = Dataset::parse(":: = <urn:x:>. s p [a, a]. graph pending {}.").unwrap();
    /// assert_eq!(data.triple_count(), 5);
    /// assert_eq!(data.named_graphs().len(), 1);
    /// let copy = Dataset::parse(&data.to_ebo()).unwrap();
    /// assert!(data.is_isomorphic_to(&copy));
    /// ```
    pub fn parse(source: &str) -> Result<Self, Diagnostic> {
        Self::from_parse(&parse(source, Entry::Dataset))
    }

    /// Reuse a checked syntax tree. No partially lowered graph escapes on error.
    pub fn from_parse(parsed: &Parse) -> Result<Self, Diagnostic> {
        Self::from_parse_at(parsed, "")
    }
    pub fn from_parse_at(parsed: &Parse, resource: &str) -> Result<Self, Diagnostic> {
        lower::lower(parsed, &ebo_core::resource_iri(resource))
    }

    pub fn default_graph(&self) -> &Graph {
        &self.graphs[&GraphName::DefaultGraph]
    }

    /// An empty named graph is present even when it has no triples.
    pub fn graph(&self, name: &GraphName) -> Option<&Graph> {
        self.graphs.get(name)
    }

    /// Default graph first, followed by named graphs in first declaration order.
    pub fn graphs(&self) -> impl ExactSizeIterator<Item = (&GraphName, &Graph)> {
        self.graphs.iter()
    }

    pub fn named_graphs(&self) -> impl ExactSizeIterator<Item = (&GraphName, &Graph)> {
        self.graphs().skip(1)
    }

    /// Count distinct graph/triple pairs. Quoted triples add no assertions.
    pub fn triple_count(&self) -> usize {
        self.graphs.values().map(|g| g.len()).sum()
    }

    /// Includes blank graph names, list cells and blanks inside triple terms.
    pub fn blank_count(&self) -> usize {
        *self.blank_count.get_or_init(|| self.count_blanks())
    }
}

impl Dataset {
    /// Union of complete datasets. Keep graph names (even empty graphs),
    /// blank identities and all assertion occurrences.
    pub fn merge(&self, other: &Self) -> Self {
        let mut out = self.clone();
        for (name, graph) in &other.graphs {
            out.graphs.entry(name.clone()).or_default().extend(graph);
        }
        out.blank_count = OnceLock::new();
        out
    }

    pub fn select(&self, name: &GraphName) -> Option<Self> {
        let mut out = Self::default();
        out.graphs
            .insert(GraphName::DefaultGraph, self.graph(name)?.clone());
        out.blank_count = OnceLock::new();
        Some(out)
    }

    /// Retain the identities and source ranges of surviving assertions.
    /// Named graphs require an explicit edit target outside this operation.
    pub fn default_difference(&self, other: &Self) -> Option<Self> {
        if self.named_graphs().len() != 0 {
            return None;
        }
        self.difference_at(&GraphName::DefaultGraph, other)
    }

    /// Apply a default-graph delta to one explicit graph. An empty graph
    /// remains present. Blank node identity is scoped to the original dataset.
    pub fn difference_at(&self, name: &GraphName, other: &Self) -> Option<Self> {
        if other.named_graphs().len() != 0 {
            return None;
        }
        let mut out = self.clone();
        out.graphs.get_mut(name)?.subtract(other.default_graph());
        out.blank_count = OnceLock::new();
        Some(out)
    }

    /// Add a single default-graph delta to an explicit selection, creating
    /// the graph when necessary. Empty named graphs are part of the dataset.
    pub fn union_at(&self, name: &GraphName, other: &Self) -> Option<Self> {
        if other.named_graphs().len() != 0 {
            return None;
        }
        let mut out = self.clone();
        let graph = out.graphs.entry(name.clone()).or_default();
        graph.extend(other.default_graph());
        out.blank_count = OnceLock::new();
        Some(out)
    }

    /// Assemble a dataset from one scoped RDF import, retaining empty graphs.
    pub fn from_quads(
        names: impl IntoIterator<Item = GraphName>,
        quads: impl IntoIterator<Item = oxrdf::Quad>,
    ) -> Self {
        let mut data = Self::default();
        for g in names {
            data.graphs.entry(g).or_default();
        }
        for q in quads {
            data.graphs
                .entry(q.graph_name)
                .or_default()
                .insert(Triple::new(q.subject, q.predicate, q.object), &[]);
        }
        data
    }
    /// Construct one default graph from already scoped RDF terms. No source
    /// ranges are invented for assertions supplied by a host or a Turtle reader.
    pub fn from_triples(triples: impl IntoIterator<Item = Triple>) -> Self {
        Self::placed(triples).0
    }

    /// Like `from_triples`, with the position in the graph of each input.
    pub fn placed(triples: impl IntoIterator<Item = Triple>) -> (Self, Vec<u32>) {
        let mut data = Dataset::default();
        let graph = &mut data.graphs[&GraphName::DefaultGraph];
        let places = triples.into_iter().map(|t| graph.insert(t, &[]) as u32);
        let places = places.collect();
        (data, places)
    }

    /// Forget the names of removed triples. The rows get new numbers.
    pub fn compact(&mut self, name: &GraphName) {
        if let Some(graph) = self.graphs.get_mut(name) {
            let mut fresh = Graph::default();
            let numbers = fresh.adopt(graph);
            let rows = graph.rows().map(|row| {
                let mut ranges = Ranges::default();
                ranges.extend(graph.ranges(row));
                (row.map(|id| numbers[id as usize]), ranges)
            });
            fresh.rows = Arc::new(rows.collect());
            fresh.touch();
            *graph = fresh;
        }
    }

    fn count_blanks(&self) -> usize {
        use oxrdf::NamedOrBlankNodeRef;
        let mut blanks = HashSet::new();
        for (name, graph) in &self.graphs {
            if let GraphName::BlankNode(b) = name {
                blanks.insert(b.as_ref());
            }
            let mut seen = vec![false; graph.names.len()];
            for id in graph.rows().flatten() {
                if std::mem::replace(&mut seen[id as usize], true) {
                    continue;
                }
                let mut term = graph.name(id).term();
                while let TermRef::Triple(inner) = term {
                    if let NamedOrBlankNodeRef::BlankNode(b) = inner.subject.as_ref() {
                        blanks.insert(b);
                    }
                    term = inner.object.as_ref();
                }
                if let TermRef::BlankNode(b) = term {
                    blanks.insert(b);
                }
            }
        }
        blanks.len()
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use oxrdf::{BlankNode, NamedNode};

    #[test]
    fn positions_are_local_even_when_forks_are_read_late() {
        let iri = |i| NamedNode::new(format!("urn:fork:{i}")).unwrap();
        let row = |i| Triple::new(iri(i), iri(8), iri(9));
        let data = |ids: &[usize]| Dataset::from_triples(ids.iter().copied().map(row));
        for reverse in [false, true] {
            let base = data(&[0, 1, 2]);
            let parent = base.default_difference(&data(&[0])).unwrap();
            let left = parent.default_difference(&data(&[1])).unwrap();
            let right = parent
                .union_at(&GraphName::DefaultGraph, &data(&[3, 0]))
                .unwrap();
            let mut cases = [
                (&parent, vec![1, 2]),
                (&left, vec![2]),
                (&right, vec![1, 2, 3, 0]),
            ];
            if reverse {
                cases.reverse();
            }
            for (revision, expected) in cases {
                let graph = revision.default_graph();
                assert_eq!(graph.rows().len(), expected.len());
                assert_eq!(graph.row_at(expected.len()), None);
                for (i, id) in expected.into_iter().enumerate() {
                    let r = graph.row(row(id).as_ref()).unwrap();
                    assert_eq!(graph.position(r), Some(i));
                    assert_eq!(graph.row_at(i), Some(r));
                }
            }
        }
    }

    #[test]
    fn edit_order_survives_reinsert_compaction_and_fork() {
        let iri = |i| NamedNode::new(format!("urn:case:{i}")).unwrap();
        let row = |i| Triple::new(iri(i), iri(9), iri(10));
        let input = |ids: &[usize]| Dataset::from_triples(ids.iter().copied().map(row));
        let base = input(&[0, 1, 2, 3]);
        let mut data = base.clone();
        let mut expected = vec![0, 1, 2, 3];
        let name = GraphName::DefaultGraph;
        for i in 0..80 {
            let ids = [i % 13, (i * 7) % 13];
            let delta = input(&ids);
            if i % 3 == 0 {
                expected.retain(|id| !ids.contains(id));
                data = data.default_difference(&delta).unwrap();
            } else {
                for id in ids {
                    if !expected.contains(&id) {
                        expected.push(id);
                    }
                }
                data = data.union_at(&name, &delta).unwrap();
            }
            if i % 19 == 18 {
                data.compact(&name);
            }
            let graph = data.default_graph();
            assert_eq!(graph.rows().len(), expected.len());
            assert_eq!(graph.row_at(expected.len()), None);
            assert_eq!(
                graph.triples().map(|t| t.into_owned()).collect::<Vec<_>>(),
                expected.iter().copied().map(row).collect::<Vec<_>>()
            );
            for (j, id) in expected.iter().enumerate() {
                assert_eq!(
                    graph.position(graph.row(row(*id).as_ref()).unwrap()),
                    Some(j)
                );
            }
        }
        assert_eq!(base.triple_count(), 4);
    }

    #[test]
    fn edits_share_untouched_rows_and_preserve_dense_positions() {
        let iri = |i| NamedNode::new(format!("urn:edit:{i}")).unwrap();
        let row = |i| Triple::new(iri(i), iri(0), iri(1));
        let base = Dataset::from_triples((0..2048).map(row));
        let delta = Dataset::from_triples([row(3)]);
        let shorter = base.default_difference(&delta).unwrap();
        let extra =
            Dataset::from_triples([row(3), Triple::new(BlankNode::default(), iri(0), iri(2048))]);
        let longer = shorter.union_at(&GraphName::DefaultGraph, &extra).unwrap();
        assert_eq!(longer.blank_count(), 1);
        assert_eq!(shorter.blank_count(), 0);
        let old = base.default_graph();
        let removed = old.row(row(3).as_ref()).unwrap();
        assert_eq!(old.position(removed), Some(3));
        assert_eq!(shorter.default_graph().position(removed), None);
        assert_eq!(longer.default_graph().position(removed), Some(2047));
        for graph in [shorter.default_graph(), longer.default_graph()] {
            assert!(Arc::ptr_eq(&old.rows, &graph.rows));
            for (i, r) in graph.rows().enumerate() {
                assert_eq!(graph.position(r), Some(i));
                assert_eq!(graph.row_at(i), Some(r));
            }
        }
    }
}
