//! A graph view is built once per snapshot and shared by all pattern leaves.
mod trig;

use crate::{
    Condition, Graph, Ground,
    algebra::{
        Checked, MAX_PROOF_STEPS, Match, Matches, Obligation, Operation, Origin, PROOF_LIMIT, Plan,
        Rows, Shape, Step, Table,
    },
    graph::Support,
    join::{Found, Halt, matches},
    reason::{Arena, Fact, Fault, Regime, Trace},
    types::{Contract, Status},
};
use ebo_core::{Iri, Pattern, Port};
use ebo_data::{Dataset, Name, Row};
use oxrdf::{
    BlankNode, GraphName, NamedOrBlankNode, Term, Triple, TripleRef,
    vocab::{rdf, rdfs},
};
use oxttl::TurtleParser;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// Per graph, by the numbers of a triple in that graph.
type RowOrigins = rpds::HashTrieMap<Row, Vec<Rc<Origin>>>;
type Origins = HashMap<GraphName, RowOrigins>;

fn row_origins(
    rows: &mut RowOrigins,
    row: Row,
    init: impl FnOnce() -> Vec<Rc<Origin>>,
) -> &mut Vec<Rc<Origin>> {
    if !rows.contains_key(&row) {
        rows.insert_mut(row, init());
    }
    rows.get_mut(&row).unwrap()
}

/// What one `add` or `remove` touched, so that two revisions can be
/// compared without reading their whole graphs.
struct Revision {
    /// The data and the graph before and after this edit.
    from: (u64, u64),
    to: (u64, u64),
    name: GraphName,
    touched: Vec<Triple>,
}

/// How many edits back a revision can be compared this way.
const STEPS: usize = 32;

fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The one-based event numbers of each triple in a Turtle file.
struct Events {
    graph: ebo_data::Graph,
    /// By position, or nothing if no triple repeats.
    repeated: Option<Vec<Vec<usize>>>,
}

impl Events {
    fn new(graph: &ebo_data::Graph, places: &[u32]) -> Self {
        let count = graph.triples().len();
        let repeated = (places.len() != count).then(|| {
            let mut events = vec![Vec::new(); count];
            for (event, &place) in places.iter().enumerate() {
                events[place as usize].push(event + 1);
            }
            events
        });
        Self {
            graph: graph.clone(),
            repeated,
        }
    }

    fn of(&self, t: TripleRef) -> Vec<usize> {
        let place = self.graph.row(t).and_then(|row| self.graph.position(row));
        place.map_or_else(Vec::new, |place| match &self.repeated {
            Some(events) => events[place].clone(),
            None => vec![place + 1],
        })
    }
}

#[derive(Clone)]
pub struct Data {
    pub source: String,
    pub dataset: Dataset,
    original: Option<Rc<str>>,
    events: Option<Rc<Events>>,
    origins: Rc<Origins>,
    /// The rule program whose conclusions fill the default graph.
    derivation: Option<Rc<crate::logic::Derivation>>,
    /// Names this data among all others. A copy keeps it.
    stamp: u64,
    /// The latest edits that led here, the oldest first.
    steps: Vec<Rc<Revision>>,
}

impl std::fmt::Debug for Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Data")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Only literal graphs can cross a worker boundary as a bare dataset. Its
/// clone carries the original blank labels and every assertion occurrence.
pub(crate) struct FrozenGraph {
    source: String,
    dataset: Dataset,
}

impl FrozenGraph {
    pub(crate) fn capture(data: &Data) -> Result<Self, String> {
        if data.original.is_some()
            || data.events.is_some()
            || !data.origins.is_empty()
            || data.derivation.is_some()
        {
            return Err("parallel graph requires unmodified literal data".into());
        }
        Ok(Self {
            source: data.source.clone(),
            dataset: data.dataset.clone(),
        })
    }

    pub(crate) fn restore(&self) -> Rc<Data> {
        Rc::new(Data::new(self.source.clone(), self.dataset.clone()))
    }
}

impl Data {
    pub fn new(source: String, dataset: Dataset) -> Self {
        Self {
            source,
            dataset,
            original: None,
            events: None,
            origins: Rc::default(),
            derivation: None,
            stamp: stamp(),
            steps: Vec::new(),
        }
    }

    /// Conclusions stay tied to the derivation that established them.
    pub(crate) fn concluded(
        source: String,
        dataset: Dataset,
        run: Rc<crate::logic::Derivation>,
    ) -> Self {
        Self {
            derivation: Some(run),
            ..Self::new(source, dataset)
        }
    }

    pub fn load(source: &str, bytes: &[u8]) -> Result<Self, String> {
        Self::load_at(source, source, bytes)
    }
    pub fn load_at(source: &str, resource: &str, bytes: &[u8]) -> Result<Self, String> {
        let mut events = None;
        let dataset = if source.ends_with(".ebo") {
            let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
            Dataset::from_parse_at(
                &ebo_syntax::parse(text, ebo_syntax::Entry::Dataset),
                resource,
            )
            .map_err(|d| format!("[{}] {}", d.code, d.message))?
        } else if source.ends_with(".trig") {
            trig::load(bytes)?
        } else {
            let mut blanks = HashMap::new();
            let mut failed = None;
            let triples = TurtleParser::new()
                .for_slice(bytes)
                .map_while(|event| event.map_err(|e| failed = Some(e)).ok())
                .map(|mut t| {
                    scope(&mut t, &mut blanks);
                    t
                });
            let (dataset, places) = Dataset::placed(triples);
            if let Some(e) = failed {
                return Err(format!("invalid Turtle ({e})"));
            }
            if !places.is_empty() {
                events = Some(Rc::new(Events::new(dataset.default_graph(), &places)));
            }
            dataset
        };
        Ok(Self {
            source: format!("{}@{}", source, ebo_modules::content_id(bytes)),
            dataset,
            events,
            original: None,
            origins: Rc::default(),
            derivation: None,
            stamp: stamp(),
            steps: Vec::new(),
        })
    }

    /// The sources of one row of `graph`, which is the graph `name` here.
    pub(crate) fn origins(
        &self,
        name: &GraphName,
        graph: &ebo_data::Graph,
        row: Row,
        source: &Rc<str>,
    ) -> Vec<Rc<Origin>> {
        self.origins
            .get(name)
            .and_then(|m| m.get(&row))
            .cloned()
            .unwrap_or_else(|| {
                vec![Rc::new(Origin {
                    source: self.original.clone().unwrap_or_else(|| source.clone()),
                    events: self
                        .events
                        .as_ref()
                        .map_or_else(Vec::new, |events| events.of(graph.triple(row))),
                    ranges: graph.ranges(row).to_vec(),
                    proof: self
                        .derivation
                        .as_ref()
                        .filter(|_| name.is_default_graph())
                        .and_then(|run| run.justify(graph.triple(row))),
                })]
            })
    }

    /// Dataset union retains the named graph catalogue and per-source evidence.
    pub fn merge_dataset(&self, other: &Data) -> Self {
        let dataset = self.dataset.merge(&other.dataset);
        let mut origins = Origins::new();
        for data in [self, other] {
            let source = Rc::from(data.source.as_str());
            for (name, graph) in data.dataset.graphs() {
                let merged = dataset.graph(name).expect("merged graph");
                let target = origins.entry(name.clone()).or_default();
                for row in graph.rows() {
                    let place = merged.row(graph.triple(row)).expect("merged triple");
                    let all = row_origins(target, place, Vec::new);
                    for origin in data.origins(name, graph, row, &source) {
                        if !all.iter().any(|old| {
                            old.source == origin.source
                                && old.ranges == origin.ranges
                                && old.events == origin.events
                        }) {
                            all.push(origin)
                        }
                    }
                }
            }
        }
        Self {
            source: format!("({} + {})", self.source, other.source),
            dataset,
            original: None,
            events: None,
            derivation: None,
            origins: Rc::new(origins),
            stamp: stamp(),
            steps: Vec::new(),
        }
    }

    /// The part of this dataset that some source states without a rule, and
    /// the inputs of every rule program that contributed to it. Conclusions
    /// that were not edited add nothing to their own inputs.
    pub(crate) fn stated(&self) -> (Option<Dataset>, Vec<Rc<Data>>) {
        let edited = self.origins.values().flat_map(|g| g.values()).flatten();
        let runs = self
            .derivation
            .iter()
            .chain(edited.filter_map(|o| Some(&o.proof.as_ref()?.run)));
        let mut inputs: Vec<Rc<Data>> = Vec::new();
        for run in runs {
            if !inputs.iter().any(|d| Rc::ptr_eq(d, run.data())) {
                inputs.push(run.data().clone());
            }
        }
        if inputs.is_empty() {
            return (Some(self.dataset.clone()), inputs);
        }
        if self.derivation.is_some() && self.original.is_none() {
            return (None, inputs);
        }
        let source = Rc::from(self.source.as_str());
        let mut quads = Vec::new();
        for (name, graph) in self.dataset.graphs() {
            for row in graph.rows() {
                let origins = self.origins(name, graph, row, &source);
                if origins.iter().any(|o| {
                    o.proof
                        .as_ref()
                        .is_none_or(|j| j.run.assertion(j.id).is_some_and(crate::logic::is_stated))
                }) {
                    quads.push(graph.triple(row).into_owned().in_graph(name.clone()));
                }
            }
        }
        let names = self.dataset.graphs().map(|(n, _)| n.clone());
        (Some(Dataset::from_quads(names, quads)), inputs)
    }

    pub fn select_graph(&self, name: &GraphName) -> Option<Self> {
        let dataset = self.dataset.select(name)?;
        let source = Rc::from(self.source.as_str());
        let g = self.dataset.graph(name)?;
        let origins = g
            .rows()
            .map(|row| (row, self.origins(name, g, row, &source)))
            .collect();
        Some(Self {
            source: format!("{} graph {name}", self.source),
            dataset,
            original: None,
            events: None,
            derivation: None,
            origins: Rc::new(HashMap::from([(GraphName::DefaultGraph, origins)])),
            stamp: stamp(),
            steps: Vec::new(),
        })
    }

    /// Set union keeps a shared blank node shared. Independently loaded
    /// blank nodes already carry distinct identities.
    pub fn union(&self, other: &Data) -> Result<Self, String> {
        if [self, other]
            .iter()
            .any(|d| d.dataset.named_graphs().len() != 0)
        {
            return Err("graph union requires two single default graphs".into());
        }
        let dataset = self.dataset.merge(&other.dataset);
        let merged = dataset.default_graph();
        let mut origins = RowOrigins::new();
        for data in [self, other] {
            let source = Rc::from(data.source.as_str());
            let g = data.dataset.default_graph();
            for row in g.rows() {
                let place = merged.row(g.triple(row)).expect("merged triple");
                let all = row_origins(&mut origins, place, Vec::new);
                for origin in data.origins(&GraphName::DefaultGraph, g, row, &source) {
                    if !all.iter().any(|old| old.source == origin.source) {
                        all.push(origin)
                    }
                }
            }
        }
        Ok(Self {
            source: format!("({} | {})", self.source, other.source),
            original: None,
            dataset,
            origins: Rc::new(HashMap::from([(GraphName::DefaultGraph, origins)])),
            events: None,
            derivation: None,
            stamp: stamp(),
            steps: Vec::new(),
        })
    }

    pub fn difference(&self, other: &Data) -> Result<Self, String> {
        if self.dataset.named_graphs().len() != 0 {
            return Err("graph subtraction requires two single default graphs".into());
        }
        self.remove(&GraphName::DefaultGraph, other)
    }

    /// Set insertion preserves duplicate sources independently of membership.
    pub fn add(&self, name: &GraphName, other: &Data) -> Result<Self, String> {
        let dataset = self
            .dataset
            .union_at(name, &other.dataset)
            .ok_or("select a single default graph delta")?;
        let source = self
            .original
            .clone()
            .unwrap_or_else(|| Rc::from(self.source.as_str()));
        let extra = Rc::from(other.source.as_str());
        let mut origins = self.origins.clone();
        let bucket = Rc::make_mut(&mut origins).entry(name.clone()).or_default();
        let old = self.dataset.graph(name);
        let new = dataset.graph(name).expect("edited graph");
        let added = other.dataset.default_graph();
        for row in added.rows() {
            // An edit keeps the numbers of all triples that were there before.
            let place = new.row(added.triple(row)).expect("added triple");
            let all = row_origins(bucket, place, || {
                old.filter(|g| g.ordinal(place).is_some())
                    .map(|g| self.origins(name, g, place, &source))
                    .unwrap_or_default()
            });
            for o in other.origins(&GraphName::DefaultGraph, added, row, &extra) {
                if !all.contains(&o) {
                    all.push(o);
                }
            }
        }
        let stamp = stamp();
        let steps = self.stepped(name, &dataset, stamp, other);
        Ok(Self {
            source: format!("({} {name} + {})", self.source, other.source),
            original: Some(source),
            dataset,
            events: self.events.clone(),
            derivation: self.derivation.clone(),
            origins,
            stamp,
            steps,
        })
    }

    pub fn remove(&self, name: &GraphName, other: &Data) -> Result<Self, String> {
        let mut dataset = self
            .dataset
            .difference_at(name, &other.dataset)
            .ok_or("select an existing graph and a single default graph delta")?;
        let mut origins = self.origins.clone();
        let left = dataset.graph(name).expect("edited graph").clone();
        if let Some(known) = Rc::make_mut(&mut origins).get_mut(name) {
            let old = self.dataset.graph(name).expect("existing graph");
            for triple in other.dataset.default_graph().triples() {
                if let Some(row) = old.row(triple) {
                    known.remove_mut(&row);
                }
            }
        }
        if left.is_sparse() {
            dataset.compact(name);
            let new = dataset.graph(name).expect("edited graph");
            if let Some(known) = Rc::make_mut(&mut origins).get_mut(name) {
                let moved = |(row, all)| (new.row(left.triple(row)).expect("kept triple"), all);
                *known = known
                    .iter()
                    .map(|(k, v)| (*k, v.clone()))
                    .map(moved)
                    .collect();
            }
        }
        let stamp = stamp();
        let steps = self.stepped(name, &dataset, stamp, other);
        Ok(Self {
            source: format!("({} {name} - {})", self.source, other.source),
            original: Some(
                self.original
                    .clone()
                    .unwrap_or_else(|| Rc::from(self.source.as_str())),
            ),
            dataset,
            events: self.events.clone(),
            derivation: self.derivation.clone(),
            origins,
            stamp,
            steps,
        })
    }

    /// The edits of a revision made by adding or removing `other`.
    fn stepped(
        &self,
        name: &GraphName,
        dataset: &Dataset,
        stamp: u64,
        other: &Data,
    ) -> Vec<Rc<Revision>> {
        let edit = other.dataset.default_graph();
        let version = |d: &Dataset| d.graph(name).map_or(0, |g| g.version());
        // A large edit costs as much to remember as to find again.
        let size = dataset.graph(name).map_or(0, |g| g.rows().len());
        if edit.rows().len() > 64 + size / 8 {
            return Vec::new();
        }
        let skip = (self.steps.len() + 1).saturating_sub(STEPS);
        let mut steps = self.steps[skip..].to_vec();
        steps.push(Rc::new(Revision {
            from: (self.stamp, version(&self.dataset)),
            to: (stamp, version(dataset)),
            name: name.clone(),
            touched: edit.triples().map(|t| t.into_owned()).collect(),
        }));
        steps
    }

    /// Every triple of graph `name` whose presence or sources can differ
    /// between `before` and this revision of it, if the edits are known.
    pub(crate) fn touched_since(
        &self,
        before: &Data,
        name: &GraphName,
    ) -> Option<HashSet<&Triple>> {
        let version = |d: &Data| d.dataset.graph(name).map_or(0, |g| g.version());
        // Sources without an edit of their own carry this label.
        let kept = before.original.as_deref().unwrap_or(before.source.as_str());
        if self.original.as_deref() != Some(kept) {
            return None;
        }
        let mut at = (self.stamp, version(self));
        let mut touched = HashSet::new();
        for step in self.steps.iter().rev() {
            if step.to != at {
                return None;
            }
            if step.name == *name {
                touched.extend(&step.touched);
            }
            at = step.from;
            if at == (before.stamp, version(before)) {
                return Some(touched);
            }
        }
        None
    }
}

/// A term as a view numbers it.
fn ground(term: Term) -> Ground {
    match term {
        Term::NamedNode(iri) => Ground::Iri(Arc::new(iri)),
        term => Ground::Other(term.to_string().into()),
    }
}

// Turtle reader labels belong to one parse, including inside quoted triples.
fn scope(t: &mut Triple, names: &mut HashMap<BlankNode, BlankNode>) {
    if let NamedOrBlankNode::BlankNode(b) = &mut t.subject {
        *b = names.entry(b.clone()).or_default().clone();
    }
    match &mut t.object {
        Term::BlankNode(b) => *b = names.entry(b.clone()).or_default().clone(),
        Term::Triple(inner) => scope(inner, names),
        _ => (),
    }
}

pub struct View {
    pub(crate) schema: Option<Rc<crate::program::traversal::Schema>>,
    pub data: Rc<Data>,
    pub profile: Regime,
    pub name: GraphName,
    pub complete: BTreeSet<Iri>,
    /// Subject-local coverage of direct outgoing edges only. It cannot
    /// close the inverse image, an arbitrary join or an anti-join.
    pub scoped: BTreeSet<(Iri, Iri)>,
    /// An explicit, revision-relative closed path observation.
    pub paths_closed: bool,
    pub(crate) graph: Graph,
    identity: Rc<str>,
    // Two snapshot calls over the same data have distinct tensor axes.
    axis_identity: Arc<()>,
    arena: Rc<Arena>,
    pub(crate) watch_delta: crate::incremental::SharedDelta,
    visible: Option<Rc<[usize]>>,
}

/// Worker copies rebuild local indexes. The unforgeable tensor identity
/// stays paired with the exact graph and the admitted default view profile.
pub(crate) struct FrozenSnapshot {
    data: FrozenGraph,
    axis_identity: Arc<()>,
}

impl FrozenSnapshot {
    pub(crate) fn capture(v: &View) -> Result<Self, String> {
        if v.profile != Regime::None
            || v.name != GraphName::DefaultGraph
            || v.schema.is_some()
            || v.paths_closed
            || !v.scoped.is_empty()
            || !v.complete.is_empty()
            || v.is_canonical()
            || v.supports().is_some()
        {
            return Err("parallel snapshot requires the default static profile".into());
        }
        Ok(Self {
            data: FrozenGraph::capture(&v.data)?,
            axis_identity: v.axis_identity(),
        })
    }

    pub(crate) fn restore(&self) -> Result<Rc<View>, String> {
        let mut copy = View::new(
            self.data.restore(),
            Regime::None,
            GraphName::DefaultGraph,
            BTreeSet::new(),
        )
        .map_err(|f| f.message)?;
        copy.axis_identity = self.axis_identity.clone();
        Ok(Rc::new(copy))
    }
}

impl View {
    pub fn new(
        data: Rc<Data>,
        profile: impl Into<Regime>,
        name: GraphName,
        complete: BTreeSet<Iri>,
    ) -> Result<Self, Fault> {
        Self::build(data, profile.into(), name, complete, false, None)
    }

    /// Retain all direct rule firings for incremental maintenance.
    pub fn tracked(
        data: Rc<Data>,
        profile: Regime,
        name: GraphName,
        complete: BTreeSet<Iri>,
    ) -> Result<Self, Fault> {
        Self::build(data, profile, name, complete, true, None)
    }

    pub fn supports(&self) -> Option<&[crate::reason::Derivation]> {
        self.arena.supports.as_deref()
    }

    pub fn reused_facts(&self) -> usize {
        self.arena.reused
    }

    pub fn revise(&self, data: Rc<Data>) -> Result<Self, Fault> {
        let mut view = match self.shared_revision(&data) {
            Some(view) => view,
            None => Self::build(
                data,
                self.profile,
                self.name.clone(),
                self.complete.clone(),
                self.supports().is_some(),
                Some(&self.arena),
            )?,
        };
        view.schema = self.schema.clone();
        view.paths_closed = self.paths_closed;
        view.scoped = self.scoped.clone();
        if self.is_canonical() {
            view.canonicalize()
        } else {
            Ok(view)
        }
    }

    /// A view of `data` that shares this one's indexes and holds only its
    /// edits: the same answers as a view built whole, for the cost of the
    /// edit. Fall back for rules, canonical views and unknown edits.
    fn shared_revision(&self, data: &Rc<Data>) -> Option<Self> {
        if self.profile != Regime::None || self.is_canonical() {
            return None;
        }
        // A skipped remove followed by an insert can change order without
        // changing membership. Fact IDs also determine provenance. For a
        // batch, rebuild in dataset order and still use the fast watch delta.
        if data.steps.last()?.from.0 != self.data.stamp {
            return None;
        }
        let selected = data.dataset.graph(&self.name)?;
        let touched = data.touched_since(&self.data, &self.name)?;
        let mut removed = Vec::new();
        let mut added = Vec::new();
        for triple in touched {
            let now = selected.row(triple.as_ref());
            match (self.row_of(triple), now) {
                (Some(row), None) => removed.push(row),
                (None, Some(row)) => added.push((selected.ordinal(row)?, triple)),
                _ => (),
            }
        }
        added.sort_unstable_by_key(|&(position, _)| position);
        let mut terms = self.graph.terms.revision();
        for &id in removed.iter().flatten() {
            terms.remove(id);
        }
        let added: Vec<_> = added
            .into_iter()
            .map(|(_, triple)| {
                [
                    triple.subject.clone().into(),
                    Term::from(triple.predicate.clone()),
                    triple.object.clone(),
                ]
                .map(|term| terms.add(ground(term)))
            })
            .collect();
        let index = self.graph.index.revised(&removed, &added)?;
        let terms = Arc::new(terms);
        let arena = self
            .arena
            .revised(data.clone(), terms.clone(), removed.len(), index.order());
        let graph = Graph {
            terms,
            index,
            occurrences: Vec::new(),
            rdf_type: self.graph.rdf_type,
            subclass: self.graph.subclass,
        };
        let identity = format!("{} {} {}", data.source, self.name, self.profile.name()).into();
        Some(Self {
            data: data.clone(),
            profile: self.profile,
            name: self.name.clone(),
            complete: self.complete.clone(),
            scoped: BTreeSet::new(),
            paths_closed: false,
            graph,
            identity,
            axis_identity: Arc::new(()),
            arena: Rc::new(arena),
            watch_delta: Default::default(),
            schema: None,
            visible: None,
        })
    }

    fn build(
        data: Rc<Data>,
        profile: Regime,
        name: GraphName,
        complete: BTreeSet<Iri>,
        track: bool,
        previous: Option<&Arena>,
    ) -> Result<Self, Fault> {
        let selected = data.dataset.graph(&name).ok_or_else(|| {
            Fault::new("P001", format!("missing graph {name} in {}", data.source))
        })?;
        let mut graph = Graph::empty();
        let terms = Arc::make_mut(&mut graph.terms);
        let mut rows = Vec::with_capacity(selected.rows().len());
        // Number the terms of this view in the order of their first use.
        let mut numbers = vec![None; selected.name_count()];
        for row in selected.rows() {
            let row = row.map(|name| {
                *numbers[name as usize].get_or_insert_with(|| {
                    terms.add(match selected.name(name) {
                        Name::Iri(iri) => Ground::Iri(iri.clone()),
                        Name::Other(term) => Ground::Other(term.to_string().into()),
                    })
                })
            });
            graph.index.insert(row, Support::Fact(rows.len() as u32));
            rows.push(row);
        }
        let mut arena = Arena::seed(data.clone(), name.clone(), rows, track);
        arena.close(&mut graph, profile, previous)?;
        let identity = format!("{} {name} {}", data.source, profile.name()).into();
        Ok(Self {
            data,
            profile,
            name,
            complete,
            scoped: BTreeSet::new(),
            paths_closed: false,
            graph,
            identity,
            axis_identity: Arc::new(()),
            arena: Rc::new(arena),
            watch_delta: Default::default(),
            schema: None,
            visible: None,
        })
    }

    /// A default closed view owns its Data directly and through its Arena.
    /// This checks a sufficient, deliberately conservative cache-only case.
    /// Independent traces and graph-scoped axes must also have no owners.
    pub(crate) fn closed_cache_payload_is_unshared(&self) -> bool {
        self.paths_closed
            && self.profile == Regime::None
            && self.name == GraphName::DefaultGraph
            && Rc::strong_count(&self.data) == 2
            && Rc::strong_count(&self.arena) == 1
            && Arc::strong_count(&self.axis_identity) == 1
    }

    pub(crate) fn scope(&self) -> Rc<str> {
        self.identity.clone()
    }

    pub(crate) fn axis_identity(&self) -> Arc<()> {
        self.axis_identity.clone()
    }

    pub fn coverage(&self) -> serde_json::Value {
        serde_json::json!({"graph":self.name.to_string(),"profile":self.profile.name(),
            "canonical": self.is_canonical(), "all": self.paths_closed,
            "complete":self.complete.iter().map(|p|p.as_str()).collect::<Vec<_>>(),
            "scoped": self.scoped.iter().map(|(s,p)|[s.as_str(),p.as_str()]).collect::<Vec<_>>()})
    }
    /// Existing plan and scorer pins use a list of predicates. Preserve their
    /// bytes for that case and commit to all additional claims when present.
    pub(crate) fn coverage_key(&self) -> serde_json::Value {
        if self.scoped.is_empty() && !self.paths_closed {
            serde_json::json!(self.complete.iter().map(|p| p.as_str()).collect::<Vec<_>>())
        } else {
            self.coverage()
        }
    }

    /// A counterfactual changes the selected assertions, never the observation
    /// contract. The selected source graph is materialized as the trial default.
    pub(crate) fn trial(&self, data: Data, tracked: bool) -> Result<View, Fault> {
        let mut view = Self::build(
            data.into(),
            self.profile,
            GraphName::DefaultGraph,
            self.complete.clone(),
            tracked,
            None,
        )?;
        view.paths_closed = self.paths_closed;
        view.scoped = self.scoped.clone();
        Ok(view)
    }

    pub(crate) fn changed_coverage(&self, other: &View) -> bool {
        self.paths_closed != other.paths_closed
            || self.complete != other.complete
            || self.scoped != other.scoped
    }

    pub(crate) fn rebuilt(&self, track: bool) -> Result<View, Fault> {
        let mut fresh = Self::build(
            self.data.clone(),
            self.profile,
            self.name.clone(),
            self.complete.clone(),
            track,
            None,
        )?;
        fresh.paths_closed = self.paths_closed;
        fresh.scoped = self.scoped.clone();
        if self.is_canonical() {
            fresh.canonicalize()
        } else {
            Ok(fresh)
        }
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn facts(&self) -> impl ExactSizeIterator<Item = Fact<'_>> {
        self.indexed_facts().map(|(_, fact)| fact)
    }

    pub(crate) fn indexed_facts(&self) -> impl ExactSizeIterator<Item = (usize, Fact<'_>)> {
        let len = self
            .visible
            .as_ref()
            .map_or(self.arena.len(), |ids| ids.len());
        (0..len).map(move |i| {
            let id = self.visible.as_ref().map_or(i, |ids| ids[i]);
            (id, self.fact(id))
        })
    }

    /// Lazily expose materialized conclusions and their support for tools.
    pub fn inferred(&self) -> impl Iterator<Item = (Fact<'_>, Trace)> {
        self.indexed_facts()
            .filter(|(_, fact)| fact.is_derived())
            .map(move |(id, fact)| (fact, self.trace(vec![id])))
    }

    pub fn fact(&self, id: usize) -> Fact<'_> {
        self.arena.fact(id)
    }

    /// The fact that states `triple`, if there is one.
    pub(crate) fn find(&self, triple: &Triple) -> Option<Fact<'_>> {
        let row = self.row_of(triple)?;
        Some(self.fact(crate::reason::fact_id(&self.graph, &row)?))
    }

    /// The numbers of a triple that this view states.
    fn row_of(&self, triple: &Triple) -> Option<[u32; 3]> {
        let lookup = |term: Term| self.graph.terms.lookup(&ground(term));
        let row = [
            lookup(triple.subject.clone().into())?,
            lookup(triple.predicate.clone().into())?,
            lookup(triple.object.clone())?,
        ];
        self.graph.index.edge(&row).map(|_| row)
    }

    pub fn is_canonical(&self) -> bool {
        self.visible.is_some()
    }

    /// Equality propagation has already generated the representative fact.
    /// Hide nonrepresentative IRIs in a separate index. The evidence can
    /// still refer to every original assertion. Blank nodes are never folded.
    pub fn canonicalize(&self) -> Result<Self, Fault> {
        if self.profile != Regime::OwlRl {
            return Err(Fault::new("I003", "canonicalize expects an owlRL snapshot"));
        }
        let mut hidden = BTreeSet::new();
        for f in self.arena.facts() {
            let [s, p, o] = f.triple;
            if p.text() == "http://www.w3.org/2002/07/owl#sameAs"
                && matches!((s, o), (Ground::Iri(_), Ground::Iri(_)))
                && s > o
            {
                hidden.insert(s);
            }
        }
        let mut graph = Graph::empty();
        let mut visible = Vec::new();
        for (id, f) in self.arena.facts().enumerate() {
            if f.triple.iter().any(|t| hidden.contains(t)) {
                continue;
            }
            let row = f.triple.map(|t| graph.term(t.clone()));
            graph.index.insert(row, Support::Fact(id as u32));
            visible.push(id);
        }
        Ok(Self {
            data: self.data.clone(),
            profile: self.profile,
            name: self.name.clone(),
            complete: self.complete.clone(),
            scoped: self.scoped.clone(),
            paths_closed: self.paths_closed,
            graph,
            arena: self.arena.clone(),
            watch_delta: Default::default(),
            schema: self.schema.clone(),
            visible: Some(visible.into()),
            identity: format!("{} canonical IRIs", self.identity).into(),
            axis_identity: Arc::new(()),
        })
    }

    /// Extract just the original assertions of this graph. A named graph
    /// becomes a default graph for explicit union with another selection.
    pub fn asserted(&self) -> Data {
        let selected = self.data.dataset.graph(&self.name).unwrap();
        let source = Rc::from(format!("{} {}", self.data.source, self.name));
        let origins = selected
            .rows()
            .map(|row| (row, self.data.origins(&self.name, selected, row, &source)))
            .collect();
        Data {
            source: format!("asserted({})", self.identity),
            original: None,
            dataset: self.data.dataset.select(&self.name).unwrap(),
            events: None,
            derivation: None,
            origins: Rc::new(HashMap::from([(GraphName::DefaultGraph, origins)])),
            stamp: stamp(),
            steps: Vec::new(),
        }
    }

    pub(crate) fn trace(&self, ids: Vec<usize>) -> Trace {
        self.arena.trace(ids)
    }

    /// Query a bounded bucket without losing the supporting fact identifiers.
    pub(crate) fn edges(
        &self,
        s: Option<&Ground>,
        p: &str,
        o: Option<&Ground>,
    ) -> impl Iterator<Item = (usize, Fact<'_>)> + use<'_> {
        let terms = &self.graph.terms;
        let pred = Arc::new(oxrdf::NamedNode::new_unchecked(p));
        let bucket = || {
            let p = terms.id(&pred)?;
            let s = if let Some(t) = s {
                Some(terms.lookup(t)?)
            } else {
                None
            };
            let o = if let Some(t) = o {
                Some(terms.lookup(t)?)
            } else {
                None
            };
            Some(self.graph.index.bucket(s, p, o))
        };
        bucket().unwrap_or_default().iter().map(|row| {
            let id = self.graph.index.fact(row);
            (id, self.fact(id))
        })
    }

    pub fn evaluate(&self, plan: &Plan) -> Result<Rows, Fault> {
        // Every operation remains live in the input plan. Pointer identity
        // therefore keys this one evaluation only. Each use still has its
        // own witness position and may choose any compatible assignment.
        let rows = self.evaluate_inner(plan, 0, &mut HashMap::new())?;
        Ok(Rc::unwrap_or_clone(rows).trimmed())
    }

    fn evaluate_inner(
        &self,
        plan: &Plan,
        depth: usize,
        memo: &mut HashMap<*const Operation, Rc<Rows>>,
    ) -> Result<Rc<Rows>, Fault> {
        if depth >= 96 {
            return Err(Fault::new("P001", "pattern composition depth exceeded"));
        }
        let id = Rc::as_ptr(&plan.op);
        if let Some(rows) = memo.get(&id) {
            return Ok(rows.clone());
        }
        let mut inner = |plan: &Plan| self.evaluate_inner(plan, depth + 1, memo);
        let rows = match plan.op.as_ref() {
            Operation::Leaf {
                pattern,
                site,
                contracts,
            } => self.leaf(pattern, site, contracts)?,
            Operation::Project(input, slots) => inner(input)?.hide(slots),
            Operation::Combine(op, left, right) => {
                let l = inner(left)?;
                let r = inner(right)?;
                l.combine_with(
                    *op,
                    &r,
                    &right.label,
                    Some(if self.paths_closed {
                        &r.predicates
                    } else {
                        &self.complete
                    }),
                )
                .map_err(|e| Fault::new("P001", e))?
            }
            Operation::AtLeast {
                input,
                required,
                by,
                distinct,
            } => inner(input)?.group(*required, by, *distinct),
        };
        if let Some(message) = crate::memory::exceeded() {
            return Err(Fault::new("M009", message));
        }
        let rows = Rc::new(rows);
        if depth > 0 && Rc::strong_count(&plan.op) > 1 {
            memo.insert(id, rows.clone());
        }
        Ok(rows)
    }

    fn leaf(&self, pattern: &Pattern, site: &str, contracts: &[Contract]) -> Result<Rows, Fault> {
        let mut rows = Rows::new(pattern.names().map(String::from).collect());
        for atom in pattern.atoms() {
            let p = &atom.predicate.value;
            rows.predicates.insert(p.clone());
            if self.profile == Regime::Subclass && p.as_str() == rdf::TYPE.as_str() {
                rows.predicates
                    .insert(Arc::new(rdfs::SUB_CLASS_OF.into_owned()));
            }
        }
        let graph = &self.graph;
        let conditions = Condition::compile(pattern, &graph.terms);
        let columns: Vec<_> = pattern.columns().iter().map(|c| c.slot.value).collect();
        let shape = self.pattern_shape(site, pattern);
        let slots = pattern.variables().len();
        let found = matches(graph, &conditions, slots, &columns, MAX_PROOF_STEPS);
        let Found {
            rows: count,
            mut cells,
            facts,
        } = found.map_err(|halt| match halt {
            Halt::Rows => Fault::new("P001", PROOF_LIMIT),
            Halt::Memory(message) => Fault::new("M009", message),
        })?;
        let mut matches = Matches::new(shape, facts);
        if !contracts.is_empty() {
            for row in 0..count {
                let checked = self.checked(contracts, matches.at(row as u32))?;
                matches.check(checked);
                if let Some(message) = crate::memory::exceeded() {
                    return Err(Fault::new("M009", message));
                }
            }
        }
        let matches = Rc::new(matches);
        // A sort entry, a step and the ends of both lists, plus the key.
        let size = count * (32 + size_of::<Step>() + 4 * columns.len());
        if let Some(message) = crate::memory::lacks(size) {
            return Err(Fault::new("M009", message));
        }
        let terms = graph.terms.dictionary(&mut cells);
        rows.keys = Table::matched(terms, columns.len(), &cells, count, |row| Step::Body {
            matches: matches.clone(),
            row,
        });
        Ok(rows)
    }

    /// How a fact number per atom binds the variables of a pattern.
    fn pattern_shape(&self, site: &str, pattern: &Pattern) -> Rc<Shape> {
        let holds = |port: &Port, slot| matches!(port, Port::Slot(s) if *s == slot);
        let variables = pattern.variables().iter().enumerate();
        let variables = variables.map(|(slot, name)| {
            let mut atoms = pattern.atoms().iter().enumerate();
            let place = atoms.find_map(|(i, atom)| {
                if holds(&atom.subject.value, slot) {
                    Some((i, 0))
                } else {
                    holds(&atom.object.value, slot).then_some((i, 2))
                }
            });
            let (atom, position) = place.expect("range-restricted pattern");
            (name.clone(), atom, position)
        });
        self.shape(site, pattern.atoms().len(), variables.collect())
    }

    pub(crate) fn shape(
        &self,
        site: &str,
        atoms: usize,
        variables: Vec<(String, usize, usize)>,
    ) -> Rc<Shape> {
        let (snapshot, arena) = (self.identity.clone(), self.arena.clone());
        Shape::new(site.into(), snapshot, arena, atoms, variables)
    }

    /// Single facts as matches, with a name for each position of interest.
    pub(crate) fn facts_as(&self, site: &str, names: &[(&str, usize)], facts: Vec<u32>) -> Matches {
        let variables = names.iter().map(|&(name, at)| (name.into(), 0, at));
        Matches::new(self.shape(site, 1, variables.collect()), facts)
    }

    /// Test the promises a signature makes about one match.
    fn checked(&self, contracts: &[Contract], found: Match) -> Result<Checked, Fault> {
        let terms = found.terms();
        let mut checks = Vec::with_capacity(contracts.len());
        let mut unproven = Vec::new();
        for hint in contracts {
            // Variables are numbered in name order.
            let (variable, subject) = terms[hint.slot];
            let check = hint.ty.check(
                Some(self),
                Some(subject),
                "RDF term",
                variable,
                hint.site.clone(),
            )?;
            if check.status != Status::Established {
                unproven.push(Obligation {
                    variable: variable.into(),
                    value: subject.clone(),
                    class: check.expected.clone(),
                    site: check.site.clone(),
                    status: check.status,
                    reason: check.reason.clone(),
                })
            }
            checks.push(check);
        }
        Ok((checks, unproven))
    }
}

#[cfg(test)]
impl View {
    // No clones: Arc/Rc counts are taken directly from the live owners.
    pub(crate) fn test_closed_owner_counts(&self) -> [usize; 3] {
        [
            Rc::strong_count(&self.data),
            Rc::strong_count(&self.arena),
            Arc::strong_count(&self.axis_identity),
        ]
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;
    use crate::reason::Basis;

    fn data(source: &str, triples: &[(u32, u32, u32)]) -> Data {
        let text: String = triples
            .iter()
            .map(|(s, p, o)| format!("<urn:s{s}> <urn:p{p}> <urn:o{o}> .\n"))
            .collect();
        Data::load(&format!("{source}.ttl"), text.as_bytes()).unwrap()
    }

    /// Facts in order, with their sources, and every bucket by fact number.
    fn contents(view: &View) -> (Vec<String>, Vec<Vec<usize>>) {
        let facts = view.facts().map(|fact| {
            let sources = match fact.basis() {
                Basis::Asserted(a) => format!("{:?}", a.origins),
                Basis::Derived { .. } => unreachable!(),
            };
            format!("{:?} {sources}", fact.triple)
        });
        let term = |kind, i| {
            Ground::Iri(Arc::new(oxrdf::NamedNode::new_unchecked(format!(
                "urn:{kind}{i}"
            ))))
        };
        let mut buckets = Vec::new();
        for p in 0..3 {
            let p = format!("urn:p{p}");
            for s in [None].into_iter().chain((0..14).map(Some)) {
                for o in [None].into_iter().chain((0..10).map(Some)) {
                    let (s, o) = (s.map(|s| term("s", s)), o.map(|o| term("o", o)));
                    let found = view.edges(s.as_ref(), &p, o.as_ref());
                    buckets.push(found.map(|(id, _)| id).collect());
                }
            }
        }
        (facts.collect(), buckets)
    }

    #[test]
    fn skipped_reinsert_moves_the_fact_and_its_evidence_together() {
        let view = |d| {
            View::tracked(d, Regime::None, GraphName::DefaultGraph, Default::default()).unwrap()
        };
        let base = view(Rc::new(data("before", &[(0, 0, 0), (1, 0, 0)])));
        let edit = data("after", &[(0, 0, 0)]);
        let removed = base.data.remove(&base.name, &edit).unwrap();
        let changed = Rc::new(removed.add(&base.name, &edit).unwrap());
        let revised = base.revise(changed.clone()).unwrap();
        assert_eq!(contents(&revised), contents(&view(changed)));
    }

    #[test]
    fn fresh_subject_churn_releases_dead_view_terms() {
        let mut last = View::tracked(
            Rc::new(data("base", &[(0, 0, 0)])),
            Regime::None,
            GraphName::DefaultGraph,
            Default::default(),
        )
        .unwrap();
        let start = last.graph.terms.len();
        for id in 1..100 {
            let edit = data("next", &[(id, 0, 0)]);
            let added = last.data.add(&last.name, &edit).unwrap();
            last = last.revise(added.into()).unwrap();
            let removed = last.data.remove(&last.name, &edit).unwrap();
            last = last.revise(removed.into()).unwrap();
            assert!(!last.graph.index.is_whole());
            assert!(last.graph.terms.len() <= start + 1);
        }
        assert_eq!(last.facts().len(), 1);
    }

    #[test]
    fn a_shared_revision_reads_like_a_view_built_whole() {
        let view = |data: Data, tracked: bool| {
            let build = if tracked { View::tracked } else { View::new };
            build(
                Rc::new(data),
                Regime::None,
                GraphName::DefaultGraph,
                Default::default(),
            )
            .unwrap()
        };
        let mut seed = 1u32;
        let mut next = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        let mut shared = 0;
        for tracked in [false, true] {
            let all: Vec<_> = (0..120).map(|i| (i % 12, i % 3, i % 8)).collect();
            let mut last = view(data("start", &all), tracked);
            // Buckets built early are the ones that revisions share.
            contents(&last);
            for step in 0..120 {
                // A few names are new, and many edits meet facts that are there.
                let edit: Vec<_> = (0..1 + next(3))
                    .map(|_| (next(14), next(3), next(10)))
                    .collect();
                let edit = data(&format!("e{}", step % 7), &edit);
                let changed = if next(2) == 0 {
                    last.data.add(&GraphName::DefaultGraph, &edit)
                } else {
                    last.data.remove(&GraphName::DefaultGraph, &edit)
                };
                let changed = Rc::new(changed.unwrap());
                shared += usize::from(last.shared_revision(&changed).is_some());
                let revised = last.revise(changed.clone()).unwrap();
                let whole = view((*changed).clone(), tracked);
                assert_eq!(contents(&revised), contents(&whole), "step {step}");
                last = revised;
            }
        }
        assert_eq!(shared, 240);
    }
}
