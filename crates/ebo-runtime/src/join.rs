//! Enumerate the assignments of a pattern body. A search too large for one
//! core is split into ordered parts, so its answers keep the sequential order.
use crate::graph::{Bucket, Edge, Edges, Graph, Id, Index, Terms, Triple};
use ebo_core::{Iri, Pattern, Port};
use std::{
    ops::ControlFlow::{self, Break, Continue},
    slice,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
};

#[derive(Clone, Copy)]
enum Argument {
    Slot(usize),
    Fixed(Id),
}

type Bindings = [Option<Id>];

impl Argument {
    fn compile(port: &Port, terms: &Terms) -> Self {
        match port {
            Port::Slot(slot) => Self::Slot(*slot),
            Port::Constant(term) => Self::Fixed(terms.lookup(term).unwrap_or(Id::MAX)),
        }
    }

    fn get(self, bindings: &Bindings) -> Option<Id> {
        match self {
            Self::Slot(i) => bindings[i],
            Self::Fixed(id) => Some(id),
        }
    }

    fn bind(self, value: Id, bindings: &mut Bindings, changes: &mut Vec<usize>) -> bool {
        if let Some(existing) = self.get(bindings) {
            return existing == value;
        }
        if let Self::Slot(i) = self {
            bindings[i] = Some(value);
            changes.push(i);
        }
        true
    }
}

pub(crate) struct Condition {
    subject: Argument,
    predicate: Id,
    object: Argument,
}

impl Condition {
    pub fn compile(pattern: &Pattern, terms: &Terms) -> Vec<Self> {
        pattern
            .atoms()
            .iter()
            .map(|atom| {
                Self::for_ports(
                    &atom.subject.value,
                    &atom.predicate.value,
                    &atom.object.value,
                    terms,
                )
            })
            .collect()
    }

    pub(crate) fn for_ports(subject: &Port, predicate: &Iri, object: &Port, terms: &Terms) -> Self {
        Self {
            subject: Argument::compile(subject, terms),
            predicate: terms.id(predicate).unwrap_or(Id::MAX),
            object: Argument::compile(object, terms),
        }
    }
    fn candidates<'a, R: Source<'a>>(&self, index: &'a Index, bindings: &Bindings) -> R {
        R::find(
            index,
            self.subject.get(bindings),
            self.predicate,
            self.object.get(bindings),
        )
    }

    pub fn ground(&self, bindings: &Bindings) -> Triple {
        [
            self.subject.get(bindings).unwrap(),
            self.predicate,
            self.object.get(bindings).unwrap(),
        ]
    }
}

/// The rows that can meet a condition. A search of a whole graph reads plain
/// slices, and only a search of a revision looks out for edits.
trait Source<'a>: Copy + Send + Sync + 'a {
    type Edges: Iterator<Item = &'a Edge>;
    fn find(index: &'a Index, s: Option<Id>, p: Id, o: Option<Id>) -> Self;
    fn count(self) -> usize;
    fn edges(self) -> Self::Edges;
    /// Pieces of about `grain` rows that give the same rows in order.
    fn pieces(self, grain: usize) -> impl Iterator<Item = Self>;
}

impl<'a> Source<'a> for &'a [Edge] {
    type Edges = slice::Iter<'a, Edge>;
    #[inline]
    fn find(index: &'a Index, s: Option<Id>, p: Id, o: Option<Id>) -> Self {
        index.whole(s, p, o)
    }
    #[inline]
    fn count(self) -> usize {
        self.len()
    }
    #[inline]
    fn edges(self) -> Self::Edges {
        self.iter()
    }
    fn pieces(self, grain: usize) -> impl Iterator<Item = Self> {
        self.chunks(grain)
    }
}

impl<'a> Source<'a> for Bucket<'a> {
    type Edges = Edges<'a>;
    fn find(index: &'a Index, s: Option<Id>, p: Id, o: Option<Id>) -> Self {
        index.bucket(s, p, o)
    }
    fn count(self) -> usize {
        self.len()
    }
    fn edges(self) -> Self::Edges {
        self.iter()
    }
    fn pieces(self, grain: usize) -> impl Iterator<Item = Self> {
        Bucket::pieces(self, grain)
    }
}

struct Frame<'a, R: Source<'a>> {
    condition: usize,
    remaining: R::Edges,
    checkpoint: usize,
}

/// Enumerate complete assignments, optionally with fixed public columns.
pub(crate) fn visit(
    graph: &Graph,
    pattern: &Pattern,
    conditions: &[Condition],
    key: Option<&[Iri]>,
    mut emit: impl FnMut(&Bindings),
) {
    let mut bindings = vec![None; pattern.variables().len()];
    if let Some(key) = key {
        if key.len() != pattern.columns().len() {
            return;
        }
        for (column, term) in pattern.columns().iter().zip(key) {
            let Some(id) = graph.terms.id(term) else {
                return;
            };
            bindings[column.slot.value] = Some(id);
        }
    }
    visit_seeded(graph, conditions, bindings, None, |row| {
        emit(row);
        true
    });
}

/// With an anchor, enumerate only assignments that use that specific new fact.
pub(crate) fn visit_seeded(
    graph: &Graph,
    conditions: &[Condition],
    bindings: Vec<Option<Id>>,
    anchor: Option<(usize, Triple)>,
    mut emit: impl FnMut(&Bindings) -> bool,
) {
    if graph.index.is_whole() {
        seeded::<&[Edge]>(graph, conditions, bindings, anchor, &mut emit);
    } else {
        seeded::<Bucket>(graph, conditions, bindings, anchor, &mut emit);
    }
}

fn seeded<'a, R: Source<'a>>(
    graph: &'a Graph,
    conditions: &[Condition],
    bindings: Vec<Option<Id>>,
    anchor: Option<(usize, Triple)>,
    emit: &mut impl FnMut(&Bindings) -> bool,
) {
    let mut start = Start::<R>::new(bindings, conditions.len());
    if let Some((index, [s, p, o])) = anchor {
        let atom = &conditions[index];
        let changes = &mut Vec::new();
        if atom.predicate != p
            || !atom.subject.bind(s, &mut start.bindings, changes)
            || !atom.object.bind(o, &mut start.bindings, changes)
        {
            return;
        }
        start.pending.swap_remove(index);
    }
    let _ = search(
        graph,
        conditions,
        start,
        &mut Each(|row: &Bindings| emit(row)),
    );
}

/// A partial assignment, the row used for each closed condition, the
/// conditions left open and, once chosen, the next of them with its rows.
#[derive(Clone)]
struct Start<R> {
    bindings: Vec<Option<Id>>,
    used: Vec<u32>,
    pending: Vec<usize>,
    first: Option<(usize, R)>,
}

impl<R> Start<R> {
    fn new(bindings: Vec<Option<Id>>, conditions: usize) -> Self {
        Self {
            bindings,
            used: vec![u32::MAX; conditions],
            pending: (0..conditions).collect(),
            first: None,
        }
    }
}

/// The open condition with the fewest rows, or the earliest of equals.
fn narrowest<'a, R: Source<'a>>(
    graph: &'a Graph,
    conditions: &[Condition],
    pending: &[usize],
    bindings: &Bindings,
) -> Option<(usize, R)> {
    pending
        .iter()
        .enumerate()
        .map(|(at, &i)| (at, i, conditions[i].candidates::<R>(&graph.index, bindings)))
        .min_by_key(|(_, i, rows)| (rows.count(), *i))
        .map(|(at, _, rows)| (at, rows))
}

trait Visitor {
    /// Called for every row tried.
    fn step(&mut self) -> ControlFlow<()>;
    /// Called for every complete assignment, with the row of each condition.
    fn emit(&mut self, bindings: &Bindings, used: &[u32]) -> ControlFlow<()>;
}

struct Each<F>(F);
impl<F: FnMut(&Bindings) -> bool> Visitor for Each<F> {
    fn step(&mut self) -> ControlFlow<()> {
        Continue(())
    }
    fn emit(&mut self, bindings: &Bindings, _: &[u32]) -> ControlFlow<()> {
        if (self.0)(bindings) {
            Continue(())
        } else {
            Break(())
        }
    }
}

/// The pending conditions and the current assignment are shared by the search
/// stack, including for long flat bodies.
fn search<'a, R: Source<'a>>(
    graph: &'a Graph,
    conditions: &[Condition],
    start: Start<R>,
    visitor: &mut impl Visitor,
) -> ControlFlow<()> {
    let Start {
        mut bindings,
        mut used,
        mut pending,
        mut first,
    } = start;
    let mut changes = Vec::new();
    let mut stack: Vec<Frame<R>> = Vec::new();
    loop {
        let next = first
            .take()
            .or_else(|| narrowest(graph, conditions, &pending, &bindings));
        if let Some((position, rows)) = next {
            stack.push(Frame {
                condition: pending.swap_remove(position),
                remaining: rows.edges(),
                checkpoint: changes.len(),
            });
        } else {
            visitor.emit(&bindings, &used)?;
        }
        loop {
            let Some(frame) = stack.last_mut() else {
                return Continue(());
            };
            for i in changes.drain(frame.checkpoint..) {
                bindings[i] = None;
            }
            if let Some(edge) = frame.remaining.next() {
                visitor.step()?;
                let atom = &conditions[frame.condition];
                let [s, _, o] = edge.row;
                // A fresh binding on the left is already visible on the
                // right, including within a single "?x p ?x" condition.
                if atom.subject.bind(s, &mut bindings, &mut changes)
                    && atom.object.bind(o, &mut bindings, &mut changes)
                {
                    used[frame.condition] = edge.entry;
                    break;
                }
            } else {
                pending.push(frame.condition);
                stack.pop();
            }
        }
    }
}

/// Every match of a body in search order: its public columns, then the fact
/// used for each condition, both row by row.
#[derive(Default)]
pub(crate) struct Found {
    pub rows: usize,
    pub cells: Vec<Id>,
    pub facts: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Halt {
    /// More matches than the caller allows.
    Rows,
    Memory(String),
}

/// Rows one core tries before others join. Smaller searches finish sooner
/// than threads would start.
const ALONE: usize = 1 << 15;
/// Parts per core, so that one with few matches does not leave a core idle.
const PARTS: usize = 64;

/// What the workers of one search share.
struct Shared<'a> {
    graph: &'a Graph,
    columns: &'a [usize],
    limit: usize,
    rows: AtomicUsize,
    stop: AtomicBool,
    halt: Mutex<Option<Halt>>,
}

impl Shared<'_> {
    fn halt(&self, why: Halt) -> ControlFlow<()> {
        self.halt.lock().unwrap().get_or_insert(why);
        self.stop.store(true, Relaxed);
        Break(())
    }
}

/// Matches a core finds before it reports them.
const REPORT: usize = 256;

struct Collect<'a> {
    shared: &'a Shared<'a>,
    found: Found,
    /// Matches not yet added to the shared count.
    fresh: usize,
    /// Rows left to try before giving up, if there is such a bound.
    patience: usize,
}

impl Collect<'_> {
    fn report(&mut self) -> ControlFlow<()> {
        let shared = self.shared;
        let fresh = std::mem::take(&mut self.fresh);
        if shared.rows.fetch_add(fresh, Relaxed) + fresh > shared.limit {
            return shared.halt(Halt::Rows);
        }
        match crate::memory::exceeded() {
            Some(message) => shared.halt(Halt::Memory(message)),
            None => Continue(()),
        }
    }
}

impl Visitor for Collect<'_> {
    #[inline]
    fn step(&mut self) -> ControlFlow<()> {
        if self.patience == 0 || self.shared.stop.load(Relaxed) {
            return Break(());
        }
        self.patience -= 1;
        Continue(())
    }

    fn emit(&mut self, bindings: &Bindings, used: &[u32]) -> ControlFlow<()> {
        let shared = self.shared;
        self.found.rows += 1;
        let cells = shared.columns.iter().map(|&slot| bindings[slot].unwrap());
        self.found.cells.extend(cells);
        let facts = used.iter().map(|&entry| shared.graph.index.number(entry));
        self.found.facts.extend(facts);
        self.fresh += 1;
        if self.fresh == REPORT {
            self.report()?;
        }
        Continue(())
    }
}

pub(crate) fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| thread::available_parallelism().map_or(1, |n| n.get().min(8)))
}

/// Find all matches with up to `slots` variables, keeping the given columns.
pub(crate) fn matches(
    graph: &Graph,
    conditions: &[Condition],
    slots: usize,
    columns: &[usize],
    limit: usize,
) -> Result<Found, Halt> {
    matches_on(cores(), ALONE, graph, conditions, slots, columns, limit)
}

fn matches_on(
    cores: usize,
    alone: usize,
    graph: &Graph,
    conditions: &[Condition],
    slots: usize,
    columns: &[usize],
    limit: usize,
) -> Result<Found, Halt> {
    let run = if graph.index.is_whole() {
        matches_in::<&[Edge]>
    } else {
        matches_in::<Bucket>
    };
    run(cores, alone, graph, conditions, slots, columns, limit)
}

fn matches_in<'a, R: Source<'a>>(
    cores: usize,
    alone: usize,
    graph: &'a Graph,
    conditions: &[Condition],
    slots: usize,
    columns: &[usize],
    limit: usize,
) -> Result<Found, Halt> {
    let shared = Shared {
        graph,
        columns,
        limit,
        rows: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
        halt: Mutex::new(None),
    };
    let collect = |start: Start<R>, patience| {
        let mut visitor = Collect {
            shared: &shared,
            found: Found::default(),
            fresh: 0,
            patience,
        };
        let done = search(graph, conditions, start, &mut visitor).is_continue()
            && visitor.report().is_continue();
        done.then_some(visitor.found)
    };
    let start = Start::<R>::new(vec![None; slots], conditions.len());
    let patience = if cores > 1 { alone } else { usize::MAX };
    if let Some(found) = collect(start.clone(), patience) {
        return Ok(found);
    }
    if let Some(halt) = shared.halt.lock().unwrap().take() {
        return Err(halt);
    }

    shared.rows.store(0, Relaxed);
    let starts = split(graph, conditions, start, cores * PARTS);
    let parts: Vec<_> = starts.iter().map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        loop {
            let at = next.fetch_add(1, Relaxed);
            let Some(start) = starts.get(at) else { break };
            let Some(found) = collect(start.clone(), usize::MAX) else {
                break;
            };
            let _ = parts[at].set(found);
        }
    };
    thread::scope(|scope| {
        for _ in 1..cores {
            // This core does all of the work if no thread can start.
            if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work();
    });
    if let Some(halt) = shared.halt.into_inner().unwrap() {
        return Err(halt);
    }
    let mut parts = parts.into_iter().map(|part| part.into_inner().unwrap());
    let mut all = parts.next().unwrap_or_default();
    let rows = shared.rows.into_inner();
    let size = rows * (columns.len() + conditions.len()) * size_of::<Id>();
    if let Some(message) = crate::memory::lacks(size) {
        return Err(Halt::Memory(message));
    }
    all.cells
        .reserve_exact(rows * columns.len() - all.cells.len());
    all.facts
        .reserve_exact(rows * conditions.len() - all.facts.len());
    for part in parts {
        all.rows += part.rows;
        all.cells.extend(part.cells);
        all.facts.extend(part.facts);
    }
    Ok(all)
}

/// Cut a search into about `want` parts. Searching them in order visits the
/// same assignments in the same order as the whole.
fn split<'a, R: Source<'a>>(
    graph: &'a Graph,
    conditions: &[Condition],
    start: Start<R>,
    want: usize,
) -> Vec<Start<R>> {
    let mut level = vec![start];
    loop {
        for start in &mut level {
            start.first = narrowest(graph, conditions, &start.pending, &start.bindings);
        }
        // Every start of a level has the same number of open conditions.
        let done = level.iter().all(|start| start.first.is_none());
        let rows = |start: &Start<R>| start.first.map_or(1, |(_, rows)| rows.count());
        let size: usize = level.iter().map(rows).sum();
        if done || size >= want {
            let grain = size.div_ceil(want).max(1);
            let mut parts = Vec::with_capacity(want + level.len());
            for start in level {
                let Some((position, rows)) = start.first else {
                    parts.push(start);
                    continue;
                };
                parts.extend(rows.pieces(grain).map(|rows| Start {
                    first: Some((position, rows)),
                    ..start.clone()
                }));
            }
            return parts;
        }
        let mut deeper = Vec::with_capacity(size);
        for start in &level {
            let (position, rows) = start.first.unwrap();
            for edge in rows.edges() {
                let mut next = start.clone();
                let condition = next.pending.swap_remove(position);
                let atom = &conditions[condition];
                let [s, _, o] = edge.row;
                let changes = &mut Vec::new();
                if atom.subject.bind(s, &mut next.bindings, changes)
                    && atom.object.bind(o, &mut next.bindings, changes)
                {
                    next.used[condition] = edge.entry;
                    deeper.push(next);
                }
            }
        }
        level = deeper;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxrdf::{NamedNode, Triple};

    fn iri(name: &str) -> NamedNode {
        NamedNode::new_unchecked(format!("urn:t:{name}"))
    }

    /// A layered graph in which `mid` nodes have very different degrees.
    fn graph() -> Graph {
        let mut graph = Graph::empty();
        let mut add = |s: String, p: &str, o: String| {
            graph.add(Triple::new(iri(&s), iri(p), iri(&o)));
        };
        for i in 0..240 {
            add(format!("a{i}"), "to", format!("m{}", (i * i) % 7));
            add(format!("m{}", (i * 5) % 9), "next", format!("b{i}"));
            add(format!("b{i}"), "kind", format!("k{}", i % 3));
        }
        graph
    }

    fn conditions(graph: &Graph) -> Vec<Condition> {
        [(0, "to", 1), (1, "next", 2), (2, "kind", 3)]
            .map(|(s, p, o)| Condition {
                subject: Argument::Slot(s),
                predicate: graph.terms.id(&iri(p).into()).unwrap(),
                object: Argument::Slot(o),
            })
            .into()
    }

    #[test]
    fn several_cores_find_the_same_matches_in_the_same_order() {
        let graph = graph();
        let conditions = conditions(&graph);
        let run = |cores, alone, limit| {
            matches_on(cores, alone, &graph, &conditions, 4, &[0, 2, 3], limit)
                .map(|found| (found.rows, found.cells, found.facts))
        };
        let whole = run(1, 0, usize::MAX).unwrap();
        assert!(whole.0 > 5000);
        assert_eq!(whole.1.len(), whole.0 * 3);
        for cores in 2..6 {
            assert_eq!(run(cores, 0, usize::MAX).unwrap(), whole);
            assert_eq!(run(cores, 100, whole.0).unwrap(), whole);
            assert_eq!(run(cores, 100, whole.0 - 1), Err(Halt::Rows));
        }
        assert_eq!(run(1, 0, whole.0 - 1), Err(Halt::Rows));
    }

    #[test]
    fn a_search_without_matches_splits_into_nothing() {
        let mut graph = graph();
        graph.add(Triple::new(iri("z"), iri("lone"), iri("y")));
        let mut conditions = conditions(&graph);
        conditions.push(Condition {
            subject: Argument::Slot(3),
            predicate: graph.terms.id(&iri("lone").into()).unwrap(),
            object: Argument::Slot(0),
        });
        let found = matches_on(4, 0, &graph, &conditions, 4, &[0], usize::MAX).unwrap();
        assert_eq!(found.rows, 0);
    }
}
