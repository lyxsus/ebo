//! Bound paths retain a snapshot, distinct RDF terms, grounded alternatives,
//! scoped access and obligations. Plain IRIs never guess a graph.
mod access;
mod observe;
pub(super) use observe::scalar;
mod reach;
mod relation;
mod resources;
mod shape;
mod symbolic;
pub(crate) use relation::Op;
pub use relation::Relation;
pub(crate) use shape::Schema;
pub use shape::Shape;

use super::{Engine, Env, Value};
use crate::{
    Ground,
    algebra::{MAX_PROOF_STEPS, Proof, listed},
    logic::replay::{Question, Start},
    reason::Trace,
    types::{Check, Status},
    view::View,
};
use ebo_core::Iri;
use ebo_modules::Result;
use ebo_syntax::Node;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Issue {
    Open,
    Existential,
    Unavailable,
    Denied,
    Invalid,
}
impl Issue {
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "unknown",
            Self::Existential => "existential",
            Self::Unavailable => "unavailable",
            Self::Denied => "denied",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: usize,
    pub max: Option<usize>,
}
impl Bounds {
    const ONE: Self = Self {
        min: 1,
        max: Some(1),
    };
    const MANY: Self = Self { min: 0, max: None };
    fn compose(self, rhs: Self) -> Self {
        // Sources can converge on one target. A product of lower bounds
        // would silently assume the endpoint sets were disjoint.
        Self {
            min: if self.min > 0 { rhs.min } else { 0 },
            max: self.max.zip(rhs.max).and_then(|(a, b)| a.checked_mul(b)),
        }
    }
}
#[derive(Clone, Default)]
struct Access {
    closed: bool,
    denied: BTreeSet<Iri>,
    unavailable: BTreeSet<Iri>,
}

#[derive(Clone)]
pub struct Traversal {
    pub view: Rc<View>,
    pub label: String,
    pub keys: BTreeMap<Ground, Vec<Proof>>,
    pub bounds: Bounds,
    pub obligations: BTreeMap<Issue, BTreeSet<String>>,
    pub existential: Vec<Trace>,
    pub checks: Vec<Check>,
    pub(super) fields: BTreeMap<String, Ground>,
    pub projection: Option<BTreeMap<Ground, BTreeMap<String, Value>>>,
    pub operation: Option<&'static str>,
    pub explain: bool,
    pub(in crate::program) shape: Option<Rc<Shape>>,
    access: Rc<Access>,
    lists: Option<BTreeMap<Ground, Vec<Value>>>,
    /// The same path as a proof question, while a program is checked.
    replay: Option<Question>,
}
impl Traversal {
    pub(in crate::program) fn can_validate(&self) -> bool {
        self.shape
            .as_ref()
            .and_then(|s| s.target.as_ref())
            .is_some_and(|class| {
                let target = Ground::Iri(class.clone());
                self.keys.keys().all(|subject| {
                    self.view
                        .edges(
                            Some(subject),
                            oxrdf::vocab::rdf::TYPE.as_str(),
                            Some(&target),
                        )
                        .next()
                        .is_some()
                })
            })
            && self.access.closed
            && self.access.denied.is_empty()
            && self.access.unavailable.is_empty()
            && self.complete()
            && self.valid()
            && !self.keys.is_empty()
    }
    pub fn complete(&self) -> bool {
        !self.obligations.keys().any(|i| *i != Issue::Invalid)
    }
    pub fn valid(&self) -> bool {
        !self.obligations.contains_key(&Issue::Invalid)
    }
    pub fn status(&self) -> &'static str {
        self.obligations
            .keys()
            .next_back()
            .copied()
            .map(Issue::name)
            .unwrap_or_else(|| {
                if self.keys.is_empty() {
                    "absent"
                } else {
                    "present"
                }
            })
    }
    pub fn witness_count(&self) -> usize {
        self.keys.values().map(Vec::len).sum()
    }
    pub fn exists(&self) -> Option<bool> {
        if !self.valid() {
            None
        } else if !self.keys.is_empty() || !self.existential.is_empty() {
            Some(true)
        } else {
            self.complete().then_some(false)
        }
    }
    pub(super) fn require(&mut self, issue: Issue, reason: impl Into<String>) {
        self.obligations
            .entry(issue)
            .or_default()
            .insert(reason.into());
    }
    fn unresolved(&self, operation: &'static str) -> Value {
        let mut result = self.clone();
        result.operation = Some(operation);
        Value::Traversal(Rc::new(result))
    }
    pub(super) fn restrict(&self, term: &Ground) -> Self {
        Self {
            view: self.view.clone(),
            keys: [(term.clone(), self.keys[term].clone())].into(),
            label: term.text().into(),
            shape: self.shape.clone(),
            access: self.access.clone(),
            bounds: Bounds::ONE,
            checks: Vec::new(),
            operation: None,
            fields: Default::default(),
            projection: None,
            lists: None,
            obligations: BTreeMap::new(),
            existential: vec![],
            explain: false,
            replay: None,
        }
    }
    pub(super) fn permitted(&self, p: &Iri) -> Option<Issue> {
        if self.access.denied.contains(p) {
            Some(Issue::Denied)
        } else if self.access.unavailable.contains(p) {
            Some(Issue::Unavailable)
        } else {
            None
        }
    }
    pub(super) fn closed(&self, p: &Iri) -> bool {
        self.access.closed || self.view.complete.contains(p)
    }
}

impl Engine<'_> {
    /// At an outer skill boundary only, release views for which the cache
    /// is the sole owner of the complete graph snapshot and its identity.
    pub(super) fn prune_closed_view_cache(&mut self) {
        if self.open_blocks != 0
            || !self.active.is_empty()
            || self.tape.is_some()
            || !self.feature_reads.is_empty()
        {
            return;
        }
        self.closed_views.retain(|data, view| {
            *data != Rc::as_ptr(&view.data)
                || Rc::strong_count(view) != 1
                || !view.closed_cache_payload_is_unshared()
        });
    }

    fn closed_view(
        &mut self,
        env: &Env,
        site: &Node,
        d: Rc<crate::view::Data>,
    ) -> Result<Rc<View>> {
        let id = Rc::as_ptr(&d);
        if let Some(view) = self.closed_views.get(&id) {
            return Ok(view.clone());
        }
        let mut v = View::new(
            d,
            crate::reason::Regime::None,
            oxrdf::GraphName::DefaultGraph,
            BTreeSet::new(),
        )
        .map_err(|f| self.fault(env, site, f))?;
        v.paths_closed = true;
        let v = Rc::new(v);
        self.closed_views.insert(id, v.clone());
        Ok(v)
    }

    pub(super) fn bind_subject(
        &mut self,
        env: &Env,
        site: &Node,
        graph: Value,
        key: Value,
    ) -> Result<Value> {
        let (view, closed) = match graph {
            Value::Question(q) => {
                return self.symbolic_subject(env, site, &q, &key);
            }
            Value::Snapshot(v) => {
                let closed = v.paths_closed;
                (v, closed)
            }
            Value::Graph(d) => (self.closed_view(env, site, d)?, true),
            Value::Module(id) => {
                let d = self.resource_data(id)?;
                (self.closed_view(env, site, d)?, true)
            }
            _ => unreachable!(),
        };
        let subject = key
            .as_ground()
            .filter(|g| matches!(g, Ground::Iri(_)) || g.text().starts_with("_:"))
            .ok_or_else(|| {
                self.error(
                    env,
                    site,
                    "G001",
                    "an RDF subject must be an IRI or scoped blank node",
                )
            })?;
        let replay = self.replayed(env, site, &view, || {
            Start::Given(Rc::new([subject.clone()].into()))
        })?;
        Ok(Value::Traversal(Rc::new(Traversal {
            replay,
            view,
            label: subject.text().to_owned(),
            keys: [(subject, vec![vec![]])].into(),
            bounds: Bounds::ONE,
            obligations: BTreeMap::new(),
            existential: vec![],
            checks: vec![],
            fields: Default::default(),
            projection: None,
            operation: None,
            explain: false,
            shape: None,
            access: Rc::new(Access {
                closed,
                ..Access::default()
            }),
            lists: None,
        })))
    }

    fn follow(
        &mut self,
        env: &Env,
        node: &Node,
        prior: &Traversal,
        relation: &Relation,
        field: Option<shape::FieldContract>,
    ) -> Result<Value> {
        if prior.operation.is_some() || prior.projection.is_some() || prior.lists.is_some() {
            return Err(self.error(env,node,"G001","use a graph-bound subject or path before projecting, aggregating or reading a list"));
        }
        let result = self.follow_inner(env, node, prior, relation, field)?;
        if let Value::Traversal(path) = &result
            && let Some(reads) = self.feature_reads.last_mut()
        {
            reads.push(path.clone())
        }
        Ok(result)
    }
    fn follow_inner(
        &mut self,
        env: &Env,
        node: &Node,
        prior: &Traversal,
        relation: &Relation,
        field: Option<shape::FieldContract>,
    ) -> Result<Value> {
        let bounds = field.as_ref().map_or(Bounds::MANY, |f| f.bounds);
        let mut result = Traversal {
            view: prior.view.clone(),
            label: format!("{}::{}", prior.label, relation.label),
            keys: BTreeMap::new(),
            bounds: prior.bounds.compose(bounds),
            obligations: prior.obligations.clone(),
            existential: vec![],
            checks: prior.checks.clone(),
            fields: Default::default(),
            projection: None,
            operation: None,
            explain: false,
            shape: field.as_ref().and_then(|f| f.shape.clone()),
            access: prior.access.clone(),
            lists: None,
            replay: None,
        };
        if !prior.valid() || prior.keys.is_empty() {
            return Ok(Value::Traversal(Rc::new(result)));
        }
        let covered = |s: &Ground, p: &Iri| {
            prior.closed(p)
                || relation.direct().is_some()
                    && matches!(s,Ground::Iri(id) if prior.view.scoped.contains(&(id.clone(),p.clone())))
        };
        for p in &relation.predicates {
            if let Some(issue) = prior.permitted(p) {
                result.require(issue, p.as_str());
                return Ok(Value::Traversal(Rc::new(result)));
            }
            if prior.keys.keys().any(|s| !covered(s, p)) {
                result.require(Issue::Open, format!("complete {}", p.as_str()))
            }
        }
        let starts = prior.keys.keys().cloned().collect();
        let rows = relation
            .evaluate(&prior.view, Some(&starts))
            .map_err(|e| self.error(env, node, "G002", e))?;
        let mut counts = BTreeMap::<&Ground, usize>::new();
        let mut budget = MAX_PROOF_STEPS;
        for (pair, proofs) in &rows.keys {
            *counts.entry(pair.at(0)).or_default() += 1;
            let entry = result.keys.entry(pair[1].clone()).or_default();
            relation::product(listed(&prior.keys[&pair[0]]), proofs, entry, &mut budget)
                .map_err(|e| self.error(env, node, "G002", e))?;
        }
        for subject in prior.keys.keys() {
            let closed = relation.predicates.iter().all(|p| covered(subject, p));
            let n = counts.get(subject).copied().unwrap_or(0);
            let existential = if n == 0
                && let Some(p) = relation.direct()
            {
                result.owl_existence(subject, p)
            } else {
                false
            };
            if n > bounds.max.unwrap_or(usize::MAX) || (closed && !existential && n < bounds.min) {
                result.require(
                    Issue::Invalid,
                    format!(
                        "{} on {} has {n} values, expected {}..{}",
                        relation.label,
                        subject.text(),
                        bounds.min,
                        bounds.max.map_or("*".into(), |v| v.to_string())
                    ),
                );
            }
        }
        if let Some(field) = field {
            self.check_endpoints(env, node, &mut result, field)?
        }
        if let Some(path) = &prior.replay
            && result.lists.is_none()
        {
            let path = path
                .follow(relation, None)
                .map_err(|e| self.error(env, node, "K001", e))?;
            result.replay = Some(path);
        }
        if let Some(reasons) = result.obligations.get(&Issue::Invalid) {
            self.unmet(self.error(
                env,
                node,
                "G003",
                reasons.iter().cloned().collect::<Vec<_>>().join(", "),
            ))?;
        }
        Ok(Value::Traversal(Rc::new(result)))
    }
}

impl Traversal {
    fn owl_existence(&mut self, subject: &Ground, predicate: &Iri) -> bool {
        use crate::reason::Regime;
        if self.view.profile != Regime::OwlRl {
            return false;
        }
        let view = self.view.clone();
        let initial = self.existential.len();
        for (membership, fact) in view.edges(Some(subject), oxrdf::vocab::rdf::TYPE.as_str(), None)
        {
            let class = &fact.triple[2];
            let property = Ground::Iri(predicate.clone());
            for (on, _) in view.edges(
                Some(class),
                "http://www.w3.org/2002/07/owl#onProperty",
                Some(&property),
            ) {
                for (some, _) in view.edges(
                    Some(class),
                    "http://www.w3.org/2002/07/owl#someValuesFrom",
                    None,
                ) {
                    self.existential
                        .push(view.trace(vec![membership, on, some]));
                    self.require(
                        Issue::Existential,
                        format!(
                            "{} has an unnamed witness for {}",
                            subject.text(),
                            predicate.as_str()
                        ),
                    );
                }
            }
        }
        self.existential.len() != initial
    }
}

#[cfg(test)]
mod closed_view_diagnostics {
    use super::*;
    use crate::view::Data;
    use ebo_modules::{Program, Source};
    use serde_json::json;
    use std::rc::Weak;

    const SOURCE: &str = r#"
        ...std::prelude.
        ...std::rdf::prelude.
        ...std::tensor::prelude.
        :: = <urn:closed-view:>.
        pub walk(g) = {
            people = subjects(g,[::item]).
            people::age
        }.
        pub good(g) = {
            path = walk(g).
            unique(path)
        }.
        pub fail(g) = {
            observed = good(g).
            require(observed < 0, observed, message: "expected deliberate failure")
        }.
        pub feature(g) = {
            people = subjects(g,[::item]).
            columns = src::f::{years,score}.
            X: Float64[people,[::score,::years]] = featurize(people,columns).
            X
        }.
        pub proof(t) = cellEvidence(t,::item,::years).
        pub tick(seed) = seed.
    "#;

    fn program() -> Program {
        Program::link(
            Source::new("closed-view-diagnostic.ebo", SOURCE),
            |_, request| {
                if request != "src::f" {
                    return Err("unexpected import".into());
                }
                Ok(Source::new(
                    "f",
                    r#"
                :: = <urn:closed-view:>.
                ...std::rdf::prelude.
                pub years(p) = p::age.
                pub score(p) = unique(p::age) * 2.
            "#,
                ))
            },
        )
        .unwrap()
    }

    fn graph(number: i64) -> Rc<Data> {
        let turtle = format!("<urn:closed-view:item> <urn:closed-view:age> {number} .");
        Rc::new(Data::load("closed-view-fixture.ttl", turtle.as_bytes()).unwrap())
    }

    // Direct bound subject uses the actual cache but no Ebo block that
    // returns an unhandled Traversal value and conservatively keeps captures.
    fn direct_path(engine: &mut Engine<'_>, program: &Program, graph: &Rc<Data>) -> Rc<Traversal> {
        let subject = oxrdf::NamedNode::new("urn:closed-view:item").unwrap();
        let Value::Traversal(path) = engine
            .bind_subject(
                &Env::default(),
                &program.module(0).parse.root(),
                Value::Graph(graph.clone()),
                Value::Iri(subject.into()),
            )
            .unwrap()
        else {
            panic!("expected traversal");
        };
        assert!(path.valid() && path.complete());
        assert_eq!(path.keys.len(), 1);
        path
    }

    fn tick(engine: &mut Engine<'_>) {
        assert_eq!(
            integer(engine.skill_call("tick", vec![Value::Integer(0)]).unwrap()),
            0
        );
    }

    fn integer(value: Value) -> i64 {
        match value {
            Value::Integer(number) => number,
            other => panic!("expected integer, got {}", other.kind()),
        }
    }

    fn check_view(view: &View, number: i64) {
        let mut facts = view.edges(None, "urn:closed-view:age", None);
        let (_, fact) = facts.next().unwrap();
        assert_eq!(integer(scalar(fact.triple[2])), number);
        assert!(facts.next().is_none());
    }

    fn check_path(path: &Traversal, number: i64) {
        let known = path.known();
        assert_eq!(known.len(), 1);
        assert_eq!(integer(known.into_iter().next().unwrap()), number);
        check_view(&path.view, number);
    }

    fn row(engine: &Engine<'_>, data: &Weak<Data>, fixture: &str, phase: &str, step: usize) {
        let view = engine
            .closed_views
            .get(&data.as_ptr())
            .expect("cache entry");
        assert_eq!(Rc::as_ptr(&view.data), data.as_ptr());
        let [data_count, arena_count, axis_count] = view.test_closed_owner_counts();
        let dynamic_limit = engine.program.modules().len();
        println!(
            "CLOSED_VIEW_DIAG {}",
            json!({
                "fixture": fixture, "phase": phase, "step": step,
                "entries": engine.closed_views.len(), "capacity": engine.closed_views.capacity(),
                "viewStrong": Rc::strong_count(view), "dataStrong": data_count,
                "arenaStrong": arena_count, "axisStrong": axis_count,
                "dataWeakStrong": data.strong_count(),
                "graphRows": view.data.dataset.default_graph().rows().len(),
                "totalGraphRows": engine.closed_views.values().map(|v| v.data.dataset.default_graph().rows().len()).sum::<usize>(),
                "dynamicCaptures": engine.captures.keys().filter(|id| **id >= dynamic_limit).count(),
                "dynamicDatasets": engine.datasets.keys().filter(|id| **id >= dynamic_limit).count(),
                "openBlocks": engine.open_blocks, "active": engine.active.len()
            })
        );
    }

    fn weak_view(engine: &Engine<'_>, data: &Weak<Data>) -> Weak<View> {
        Rc::downgrade(engine.closed_views.get(&data.as_ptr()).unwrap())
    }

    #[test]
    fn fresh_ephemeral_graphs() {
        let program = program();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let untouched = graph(-1);
        let untouched_weak = Rc::downgrade(&untouched);
        drop(untouched);
        assert_eq!(untouched_weak.strong_count(), 0);
        assert!(engine.closed_views.is_empty());
        for number in 1..=64 {
            let data = graph(number);
            let observer = Rc::downgrade(&data);
            let path = direct_path(&mut engine, &program, &data);
            check_view(&path.view, number);
            let view_observer = Rc::downgrade(&path.view);
            drop(path);
            drop(data);
            assert_eq!(engine.closed_views.len(), 1);
            let cached = engine.closed_views.get(&observer.as_ptr()).unwrap();
            assert_eq!(Rc::strong_count(cached), 1);
            assert_eq!(cached.test_closed_owner_counts(), [2, 1, 1]);
            if matches!(number, 1 | 8 | 32 | 64) {
                row(
                    &engine,
                    &observer,
                    "ephemeral",
                    "before-boundary",
                    number as usize,
                );
            }
            tick(&mut engine);
            assert!(engine.closed_views.is_empty());
            assert_eq!(observer.strong_count(), 0);
            assert_eq!(view_observer.strong_count(), 0);
            assert!(
                engine
                    .captures
                    .keys()
                    .all(|id| *id < engine.program.modules().len())
            );
            if matches!(number, 1 | 8 | 32 | 64) {
                println!(
                    "CLOSED_VIEW_RELEASED {}",
                    json!({
                        "fixture":"ephemeral", "step":number,
                        "entries":engine.closed_views.len(), "capacity":engine.closed_views.capacity(),
                        "viewWeakStrong":view_observer.strong_count(), "dataWeakStrong":observer.strong_count()
                    })
                );
            }
        }
    }

    #[test]
    fn same_live_graph_identity_and_axis() {
        let program = program();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let data = graph(7);
        let weak = Rc::downgrade(&data);
        let first = direct_path(&mut engine, &program, &data);
        let view_observer = Rc::downgrade(&first.view);
        drop(first);
        // Graph alone, with no axis or Traversal retained, preserves view.
        for step in 1..=32 {
            tick(&mut engine);
            let rebound = direct_path(&mut engine, &program, &data);
            assert_eq!(Rc::as_ptr(&rebound.view), view_observer.as_ptr());
            drop(rebound);
            if matches!(step, 1 | 32) {
                row(&engine, &weak, "same-live", "graph-only", step);
            }
        }
        let current = direct_path(&mut engine, &program, &data);
        let axis = current.axis().unwrap();
        drop(current);
        let identical = graph(7);
        let rebound = direct_path(&mut engine, &program, &identical);
        assert_eq!(data.source, identical.source);
        assert_ne!(Rc::as_ptr(&rebound.view), view_observer.as_ptr());
        assert_ne!(&*rebound.axis().unwrap(), &*axis);
        assert!(!axis.belongs_to(&rebound.view));
        drop(rebound);
        drop(identical);
        drop(data);
        tick(&mut engine);
        row(&engine, &weak, "same-live", "axis-only", 33);
        let cached = engine.closed_views.get(&weak.as_ptr()).unwrap();
        assert_eq!(Rc::strong_count(cached), 1);
        assert!(axis.belongs_to(cached));
        assert_eq!(cached.test_closed_owner_counts(), [2, 1, 2]);
        drop(axis);
        tick(&mut engine);
        assert!(engine.closed_views.is_empty());
        assert_eq!(weak.strong_count(), 0);
        assert_eq!(view_observer.strong_count(), 0);
    }

    #[test]
    fn escaped_traversal_and_trace() {
        let program = program();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let data = graph(17);
        let weak = Rc::downgrade(&data);
        let path = direct_path(&mut engine, &program, &data);
        let observer = Rc::downgrade(&path.view);
        let fact_id = path
            .view
            .edges(None, "urn:closed-view:age", None)
            .next()
            .unwrap()
            .0;
        let trace = path.view.trace(vec![fact_id]);
        drop(data);
        for number in 100..116 {
            let transient = graph(number);
            drop(direct_path(&mut engine, &program, &transient));
            drop(transient);
            tick(&mut engine);
            assert_eq!(engine.closed_views.len(), 1);
        }
        check_view(&path.view, 17);
        assert_eq!(trace.assertions().len(), 1);
        assert_eq!(
            integer(scalar(trace.conclusions().next().unwrap().triple[2])),
            17
        );
        row(&engine, &weak, "escape", "path-and-trace", 16);
        drop(path);
        tick(&mut engine);
        row(&engine, &weak, "escape", "trace-only", 17);
        let cached = engine.closed_views.get(&weak.as_ptr()).unwrap();
        assert_eq!(Rc::strong_count(cached), 1);
        assert_eq!(cached.test_closed_owner_counts(), [2, 2, 1]);
        assert_eq!(trace.assertions().len(), 1);
        drop(trace);
        tick(&mut engine);
        assert!(engine.closed_views.is_empty());
        assert_eq!(weak.strong_count(), 0);
        assert_eq!(observer.strong_count(), 0);
    }

    #[test]
    fn returned_feature_tensor_and_conservative_reach() {
        let program = program();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        let data = graph(23);
        let weak = Rc::downgrade(&data);
        let tensor = engine
            .skill_call("feature", vec![Value::Graph(data.clone())])
            .unwrap();
        let Value::Labeled(labeled) = &tensor else {
            panic!("expected typed feature tensor");
        };
        assert!(labeled.features.is_some());
        assert_eq!(labeled.shape(), &[1, 2]);
        let positional = labeled.positional().unwrap();
        for (index, key) in labeled.axes()[1]
            .as_ref()
            .unwrap()
            .keys()
            .iter()
            .enumerate()
        {
            let expected = match key.text() {
                "urn:closed-view:years" => 23.0,
                "urn:closed-view:score" => 46.0,
                other => panic!("unexpected feature key {other}"),
            };
            assert_eq!(
                positional.get(index).unwrap(),
                ebo_binary::Scalar::Float(expected)
            );
        }
        // Separately document the existing unresolved owner reachability;
        // this test must not imply cache cleanup solves dynamic captures.
        assert!(tensor.reach(&mut Vec::new()).is_none());
        let origin = weak_view(&engine, &weak);
        drop(data);
        for number in 200..216 {
            let other = graph(number);
            drop(direct_path(&mut engine, &program, &other));
            drop(other);
            tick(&mut engine);
            assert_eq!(engine.closed_views.len(), 1);
        }
        let Value::Record(evidence) = engine.skill_call("proof", vec![tensor.clone()]).unwrap()
        else {
            panic!("expected evidence");
        };
        let Value::List(paths) = &evidence["paths"] else {
            panic!("expected paths");
        };
        let [Value::Traversal(path)] = paths.as_slice() else {
            panic!("expected one path");
        };
        check_path(path, 23);
        assert_eq!(Rc::as_ptr(&path.view), origin.as_ptr());
        assert!(labeled.axes()[0].as_ref().unwrap().belongs_to(&path.view));
        assert!(
            Value::Traversal(path.clone())
                .reach(&mut Vec::new())
                .is_none()
        );
        drop(evidence);
        row(&engine, &weak, "tensor", "provenance-verified", 16);
        assert!(origin.strong_count() > 1);
        drop(tensor);
        tick(&mut engine);
        // Old dynamic block captures can still root this view; no claim of
        // collection and no mutation of that separate ownership mechanism.
        row(
            &engine,
            &weak,
            "tensor",
            "separate-reachability-unresolved",
            17,
        );
        assert!(origin.strong_count() > 1);
        assert!(!engine.captures.is_empty());
    }

    #[test]
    fn scoped_success_and_error() {
        let program = program();
        let mut deny = |_: &str, _: &str| Err("no reads".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.prepare_skill().unwrap();
        for number in 1..=16 {
            for failing in [false, true] {
                let data = graph(number);
                let weak = Rc::downgrade(&data);
                if failing {
                    let failure = engine
                        .skill_call("fail", vec![Value::Graph(data.clone())])
                        .err()
                        .expect("deliberate failure");
                    assert!(failure.message.contains("expected deliberate failure"));
                } else {
                    assert_eq!(
                        integer(
                            engine
                                .skill_call("good", vec![Value::Graph(data.clone())])
                                .unwrap()
                        ),
                        number
                    );
                }
                drop(data);
                assert_eq!(engine.open_blocks, 0);
                assert!(engine.active.is_empty());
                let step = 2 * (number as usize - 1) + 1 + usize::from(failing);
                assert_eq!(engine.closed_views.len(), 1);
                row(
                    &engine,
                    &weak,
                    "scope",
                    if failing { "error" } else { "success" },
                    step,
                );
                let observer = weak_view(&engine, &weak);
                assert_eq!(
                    engine
                        .closed_views
                        .get(&weak.as_ptr())
                        .unwrap()
                        .test_closed_owner_counts(),
                    [2, 1, 1]
                );
                tick(&mut engine);
                assert!(engine.closed_views.is_empty());
                assert_eq!(weak.strong_count(), 0);
                assert_eq!(observer.strong_count(), 0);
                assert!(
                    engine
                        .captures
                        .keys()
                        .all(|id| *id < engine.program.modules().len())
                );
            }
        }
    }
}
