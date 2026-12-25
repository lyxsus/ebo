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
/// A copy shares its names and rows until one of the copies changes.
#[derive(Clone, Default, Debug)]
pub struct Graph {
    names: Arc<Names>,
    rows: Arc<IndexMap<Row, Ranges>>,
    version: u64,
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
        self.rows.keys().copied()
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
        self.rows.contains_key(&row).then_some(row)
    }

    /// The place of a row in the order of `triples`.
    pub fn position(&self, row: Row) -> Option<usize> {
        self.rows.get_index_of(&row)
    }

    pub fn ranges(&self, row: Row) -> &[TextRange] {
        self.rows.get(&row).map_or(&[], Ranges::as_slice)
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
        if self.rows.is_empty() {
            *self = other.clone();
            self.touch();
            return;
        }
        self.touch();
        let numbers = (!Arc::ptr_eq(&self.names, &other.names)).then(|| self.adopt(other));
        let rows = Arc::make_mut(&mut self.rows);
        for (&row, ranges) in &*other.rows {
            let row = match &numbers {
                Some(numbers) => row.map(|id| numbers[id as usize]),
                None => row,
            };
            rows.entry(row).or_default().extend(ranges.as_slice());
        }
    }

    fn subtract(&mut self, other: &Self) {
        let gone: HashSet<Row> = other.triples().filter_map(|t| self.row(t)).collect();
        if !gone.is_empty() {
            self.touch();
            Arc::make_mut(&mut self.rows).retain(|row, _| !gone.contains(row));
        }
    }

    /// Whether most names belong to triples that were removed.
    pub fn is_sparse(&self) -> bool {
        self.names.len() > 1024 + 8 * self.rows.len()
    }
}

/// A snapshot has exactly one default graph and an explicit named graph
/// catalogue. Cloning keeps blank node identity. Parsing allocates a new scope.
#[derive(Clone, Debug)]
pub struct Dataset {
    graphs: IndexMap<GraphName, Graph>,
    blank_count: usize,
}

impl Default for Dataset {
    fn default() -> Self {
        Self {
            graphs: IndexMap::from([(GraphName::DefaultGraph, Graph::default())]),
            blank_count: 0,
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
        self.graphs.values().map(|g| g.rows.len()).sum()
    }

    /// Includes blank graph names, list cells and blanks inside triple terms.
    pub fn blank_count(&self) -> usize {
        self.blank_count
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
        out.recount_blanks();
        out
    }

    pub fn select(&self, name: &GraphName) -> Option<Self> {
        let mut out = Self::default();
        out.graphs
            .insert(GraphName::DefaultGraph, self.graph(name)?.clone());
        out.recount_blanks();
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
        out.recount_blanks();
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
        out.recount_blanks();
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
        data.recount_blanks();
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
        data.recount_blanks();
        (data, places)
    }

    /// Forget the names of removed triples. The rows get new numbers.
    pub fn compact(&mut self, name: &GraphName) {
        if let Some(graph) = self.graphs.get_mut(name) {
            let mut fresh = Graph::default();
            let numbers = fresh.adopt(graph);
            let rows = graph.rows.iter();
            fresh.rows = Arc::new(
                rows.map(|(row, ranges)| (row.map(|id| numbers[id as usize]), ranges.clone()))
                    .collect(),
            );
            fresh.touch();
            *graph = fresh;
        }
    }

    fn recount_blanks(&mut self) {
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
        self.blank_count = blanks.len();
    }
}
