//! Data-only Ebo. Lower one source into a dataset without resolving imports,
//! executing code or consulting a graph store. Source order guides output,
//! while graph membership and isomorphism ignore order and duplicate assertions.
mod iso;
mod lower;
mod write;

pub use write::{ExportError, Format, RdfVersion};

use ebo_syntax::{Diagnostic, Entry, Parse, TextRange, parse};
use indexmap::IndexMap;
use oxrdf::{GraphName, Triple};

/// Exchange profile for this reader and writer. The host may pin this value
/// without changing the Ebo document or interpreting a comment as metadata.
pub const DATA_PROFILE: &str = "ebo-data/0.2";

/// A set of triples with a separate occurrence list for each assertion.
#[derive(Clone, Default, Debug)]
pub struct Graph {
    assertions: IndexMap<Triple, Vec<TextRange>>,
}

impl Graph {
    pub fn triples(&self) -> impl ExactSizeIterator<Item = &Triple> {
        self.assertions.keys()
    }

    pub fn contains(&self, triple: &Triple) -> bool {
        self.assertions.contains_key(triple)
    }

    /// Source byte ranges of the values that produced this triple. For
    /// generated list cells these point at the corresponding collection items.
    pub fn origins(&self, triple: &Triple) -> &[TextRange] {
        self.assertions.get(triple).map_or(&[], Vec::as_slice)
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
        self.graphs.values().map(|g| g.assertions.len()).sum()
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
            let target = out.graphs.entry(name.clone()).or_default();
            for (triple, ranges) in &graph.assertions {
                target
                    .assertions
                    .entry(triple.clone())
                    .or_default()
                    .extend_from_slice(ranges);
            }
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
        out.graphs
            .get_mut(name)?
            .assertions
            .retain(|t, _| !other.default_graph().contains(t));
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
        for (t, ranges) in &other.default_graph().assertions {
            graph
                .assertions
                .entry(t.clone())
                .or_default()
                .extend_from_slice(ranges);
        }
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
                .assertions
                .entry(Triple::new(q.subject, q.predicate, q.object))
                .or_default();
        }
        data.recount_blanks();
        data
    }
    /// Construct one default graph from already scoped RDF terms. No source
    /// ranges are invented for assertions supplied by a host or a Turtle reader.
    pub fn from_triples(triples: impl IntoIterator<Item = Triple>) -> Self {
        let mut data = Dataset::default();
        let graph = &mut data.graphs[&GraphName::DefaultGraph];
        for triple in triples {
            graph.assertions.entry(triple).or_default();
        }
        data.recount_blanks();
        data
    }

    fn recount_blanks(&mut self) {
        use oxrdf::{NamedOrBlankNode, Term};
        let mut blanks = std::collections::HashSet::new();
        for (name, graph) in &self.graphs {
            if let GraphName::BlankNode(b) = name {
                blanks.insert(b);
            }
            for mut t in graph.triples() {
                loop {
                    if let NamedOrBlankNode::BlankNode(b) = &t.subject {
                        blanks.insert(b);
                    }
                    match &t.object {
                        Term::Triple(inner) => t = inner,
                        Term::BlankNode(b) => {
                            blanks.insert(b);
                            break;
                        }
                        _ => break,
                    }
                }
            }
        }
        self.blank_count = blanks.len();
    }
}
