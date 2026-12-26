//! Maintain an explicitly declared DAG of pure computations across revisions.
//! Unlike a graph-pattern watch, these dependencies may carry arbitrary
//! immutable values, including a result's provenance and proof obligations.
use rpds::Vector;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    rc::Rc,
};

/// Stable positions in a validated topological definition. Names are retained
/// for explanations; dependency positions retain their argument order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Input {
        id: String,
    },
    Derived {
        id: String,
        dependencies: Vec<usize>,
        /// The caller must declare whether this operator is pure. An effectful
        /// operator cannot be scheduled here, even if its result is unused.
        pure: bool,
    },
}

impl Node {
    pub fn input(id: impl Into<String>) -> Self {
        Self::Input { id: id.into() }
    }

    /// Declare a deterministic function of the listed dependency values only.
    pub fn derived(id: impl Into<String>, dependencies: Vec<usize>) -> Self {
        Self::Derived {
            id: id.into(),
            dependencies,
            pure: true,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Input { id } | Self::Derived { id, .. } => id,
        }
    }

    pub fn dependencies(&self) -> &[usize] {
        match self {
            Self::Input { .. } => &[],
            Self::Derived { dependencies, .. } => dependencies,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    EmptyVersion,
    EmptyId { node: usize },
    DuplicateId { id: String },
    InvalidDependency { node: usize, dependency: usize },
    Effectful { node: usize },
    StaleRevision { current: u64 },
    Exhausted,
    UnknownNode { node: usize },
    DerivedEdit { node: usize },
    DuplicateEdit { node: usize },
    MissingInput { node: usize },
    Evaluation { node: usize, source: E },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyVersion => f.write_str("dependency evaluator must have a version"),
            Self::EmptyId { node } => write!(f, "node {node} has an empty identity"),
            Self::DuplicateId { id } => write!(f, "duplicate node identity {id:?}"),
            Self::InvalidDependency { node, dependency } => {
                write!(f, "dependency {dependency} must precede node {node}")
            }
            Self::Effectful { node } => write!(f, "node {node} is not pure"),
            Self::StaleRevision { current } => {
                write!(f, "stale dependency revision, current is {current}")
            }
            Self::Exhausted => f.write_str("dependency revision counter exhausted"),
            Self::UnknownNode { node } => write!(f, "unknown node {node}"),
            Self::DerivedEdit { node } => write!(f, "cannot edit derived node {node}"),
            Self::DuplicateEdit { node } => write!(f, "multiple edits to input {node}"),
            Self::MissingInput { node } => write!(f, "missing initial value of input {node}"),
            Self::Evaluation { node, source } => {
                write!(f, "evaluation of node {node} failed: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Evaluation { source, .. } => Some(source),
            _ => None,
        }
    }
}

type Result<T, E> = std::result::Result<T, Error<E>>;

/// A revision is an in-process identity, not just a sequence number. Two
/// siblings at the same depth must not accept one another's edit receipts.
#[derive(Clone)]
pub struct Revision {
    number: u64,
    identity: Rc<()>,
}

impl Revision {
    fn new(number: u64) -> Self {
        Self {
            number,
            identity: Rc::new(()),
        }
    }

    pub fn number(&self) -> u64 {
        self.number
    }
}

impl PartialEq for Revision {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.identity, &other.identity)
    }
}
impl Eq for Revision {}
impl fmt::Debug for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Revision")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// Positions in the immutable definition. All lists are in topological order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Derived operators actually called, including unchanged outputs.
    pub evaluated: Vec<usize>,
    /// Inputs and outputs whose complete observable values changed.
    pub changed: Vec<usize>,
    /// Reverse dependency edges visited; unchanged branches are not scanned.
    pub edges_visited: usize,
}

type Evaluator<'a, T, E> = dyn Fn(&Node, &[&T]) -> std::result::Result<T, E> + 'a;

struct Definition<'a, T, E> {
    version: String,
    nodes: Vec<Node>,
    downstream: Vec<Vec<usize>>,
    evaluate: Box<Evaluator<'a, T, E>>,
}

/// A validated immutable graph and its pinned evaluator. Reuse the graph to
/// start a fresh evaluation; construct a new graph when the contract changes.
///
/// This is an explicit pure-computation API, not an effect checker. The
/// embedding must supply a pure, deterministic evaluator and immutable values
/// whose `Eq` includes every observable field (including evidence when it
/// matters). A Rust closure's interior state cannot be checked for purity.
/// The evaluator cannot be swapped into an existing snapshot.
pub struct Dependencies<'a, T, E>(Rc<Definition<'a, T, E>>);

impl<'a, T: Eq, E> Dependencies<'a, T, E> {
    pub fn new(
        version: impl Into<String>,
        nodes: Vec<Node>,
        evaluate: impl Fn(&Node, &[&T]) -> std::result::Result<T, E> + 'a,
    ) -> Result<Self, E> {
        let version = version.into();
        if version.is_empty() {
            return Err(Error::EmptyVersion);
        }
        let mut ids = BTreeSet::new();
        let mut downstream = vec![Vec::new(); nodes.len()];
        for (index, node) in nodes.iter().enumerate() {
            if node.id().is_empty() {
                return Err(Error::EmptyId { node: index });
            }
            if !ids.insert(node.id()) {
                return Err(Error::DuplicateId {
                    id: node.id().into(),
                });
            }
            if matches!(node, Node::Derived { pure: false, .. }) {
                return Err(Error::Effectful { node: index });
            }
            for &dependency in node.dependencies() {
                if dependency >= index {
                    return Err(Error::InvalidDependency {
                        node: index,
                        dependency,
                    });
                }
                // Multiple argument positions may reference the same upstream
                // value. Visit the corresponding reverse edge only once.
                if downstream[dependency].last() != Some(&index) {
                    downstream[dependency].push(index);
                }
            }
        }
        Ok(Self(Rc::new(Definition {
            version,
            nodes,
            downstream,
            evaluate: Box::new(evaluate),
        })))
    }

    pub fn nodes(&self) -> &[Node] {
        &self.0.nodes
    }

    pub fn version(&self) -> &str {
        &self.0.version
    }

    /// Validate all initial values before calling any derived operators, then
    /// evaluate each derived node once, in dependency order.
    pub fn rebuild(
        &self,
        inputs: impl IntoIterator<Item = (usize, T)>,
    ) -> Result<Snapshot<'a, T, E>, E> {
        let mut inputs = self.0.edits(inputs)?;
        for (index, node) in self.nodes().iter().enumerate() {
            if matches!(node, Node::Input { .. }) && !inputs.contains_key(&index) {
                return Err(Error::MissingInput { node: index });
            }
        }
        let mut values = Vector::new();
        let mut changes = Changes::default();
        for (index, node) in self.nodes().iter().enumerate() {
            let value = match node {
                Node::Input { .. } => inputs.remove(&index).unwrap(),
                Node::Derived { .. } => {
                    let value = self.0.compute(index, &values)?;
                    changes.evaluated.push(index);
                    value
                }
            };
            changes.changed.push(index);
            values.push_back_mut(value);
        }
        Ok(Snapshot {
            definition: self.0.clone(),
            values,
            revision: Revision::new(0),
            changes,
        })
    }
}

impl<T, E> Definition<'_, T, E> {
    fn edits(&self, edits: impl IntoIterator<Item = (usize, T)>) -> Result<BTreeMap<usize, T>, E> {
        let mut staged = BTreeMap::new();
        for (index, value) in edits {
            match self.nodes.get(index) {
                None => return Err(Error::UnknownNode { node: index }),
                Some(Node::Derived { .. }) => return Err(Error::DerivedEdit { node: index }),
                Some(Node::Input { .. }) => {}
            }
            if staged.insert(index, value).is_some() {
                return Err(Error::DuplicateEdit { node: index });
            }
        }
        Ok(staged)
    }

    fn compute(&self, index: usize, values: &Vector<T>) -> Result<T, E> {
        let node = &self.nodes[index];
        let arguments: Vec<_> = node.dependencies().iter().map(|&j| &values[j]).collect();
        (self.evaluate)(node, &arguments).map_err(|source| Error::Evaluation {
            node: index,
            source,
        })
    }

    fn mark_dirty(&self, index: usize, dirty: &mut BTreeSet<usize>, changes: &mut Changes) {
        let dependents = &self.downstream[index];
        changes.edges_visited += dependents.len();
        dirty.extend(dependents);
    }
}

/// An immutable revision. Untouched values and their persistent-vector paths
/// remain shared with earlier snapshots; no full graph/value copy on advance.
pub struct Snapshot<'a, T, E> {
    definition: Rc<Definition<'a, T, E>>,
    values: Vector<T>,
    revision: Revision,
    changes: Changes,
}

impl<'a, T: Eq, E> Snapshot<'a, T, E> {
    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    pub fn version(&self) -> &str {
        &self.definition.version
    }

    pub fn nodes(&self) -> &[Node] {
        &self.definition.nodes
    }

    pub fn value(&self, node: usize) -> Option<&T> {
        self.values.get(node)
    }

    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    /// Apply an entire batch against the exact base revision. Only input
    /// nodes may change. All changed dependencies settle before an operator
    /// runs, and a derived node runs at most once. Failure leaves this
    /// snapshot untouched; no partial revision or delta is published.
    pub fn advance(
        &self,
        expected: &Revision,
        edits: impl IntoIterator<Item = (usize, T)>,
    ) -> Result<Self, E> {
        if expected != &self.revision {
            return Err(Error::StaleRevision {
                current: self.revision.number,
            });
        }
        let number = self
            .revision
            .number
            .checked_add(1)
            .ok_or(Error::Exhausted)?;
        let edits = self.definition.edits(edits)?;
        let mut values = self.values.clone();
        let mut changes = Changes::default();
        let mut dirty = BTreeSet::new();
        for (index, value) in edits {
            if values[index] != value {
                values.set_mut(index, value);
                changes.changed.push(index);
                self.definition.mark_dirty(index, &mut dirty, &mut changes);
            }
        }
        while let Some(index) = dirty.pop_first() {
            let next = self.definition.compute(index, &values)?;
            changes.evaluated.push(index);
            if values[index] != next {
                values.set_mut(index, next);
                changes.changed.push(index);
                self.definition.mark_dirty(index, &mut dirty, &mut changes);
            }
        }
        changes.changed.sort_unstable();
        Ok(Self {
            definition: self.definition.clone(),
            values,
            revision: Revision::new(number),
            changes,
        })
    }
}
