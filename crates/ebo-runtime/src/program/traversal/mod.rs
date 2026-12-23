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
