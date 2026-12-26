//! Maintain positive assignments once per input and evaluate the rest of a
//! policy only for affected partitions. No numeric fact IDs cross revisions.
pub(crate) mod compile;
mod delta;
pub mod dependency;
mod policy;
mod positive;
mod proof;
use crate::algebra::{
    Reason, indices,
    revision::{digest, refusal},
};
use crate::{
    Ground,
    algebra::{Key, MAX_PROOF_STEPS, PROOF_LIMIT, Plan, Rows, Step},
    join::{Condition, visit_seeded},
    reason::{Fault, fact_id},
    view::View,
};
use compile::Query;
use policy::{Mode, Policy};
use positive::Positive;

pub use delta::Delta;
pub(crate) use delta::SharedDelta;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub type Row = [Ground; 3];
type Witnesses = rpds::RedBlackTreeSet<Rc<Key>>;
type Assignments = rpds::RedBlackTreeMap<Key, Witnesses>;
type Result<T> = std::result::Result<T, Fault>;
fn err(s: impl Into<String>) -> Fault {
    Fault::new("J001", s)
}

#[derive(Default)]
pub struct Changes {
    pub added: BTreeSet<Key>,
    pub removed: BTreeSet<Key>,
    pub evidence: BTreeSet<Key>,
    pub inserted_witnesses: usize,
    pub deleted_witnesses: usize,
    pub facts: Delta,
    pub reused_delta: bool,
    /// Keys whose negative or unresolved explanation changed.
    pub reason_changed: BTreeSet<Key>,
    pub completeness_changed: bool,
    pub partitions_evaluated: usize,
    pub partitions_reused: usize,
}

/// Negative outcomes for a summary. Full derivations are materialized by
/// an explicit explanation or a request for the complete relation.
#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rejection<'a> {
    MissingPositiveEvidence,
    InsufficientCount {
        column: &'a str,
        required: usize,
        count: usize,
    },
    Excluded {
        pattern: &'a str,
    },
    Incomplete {
        pattern: &'a str,
        missing: Vec<&'a str>,
    },
}
impl<'a, S> From<&'a Reason<S>> for Rejection<'a> {
    fn from(r: &'a Reason<S>) -> Self {
        match r {
            Reason::Missing => Self::MissingPositiveEvidence,
            Reason::Count {
                column,
                required,
                groups,
            } => Self::InsufficientCount {
                column,
                required: *required,
                count: groups.len(),
            },
            Reason::Excluded { pattern, .. } => Self::Excluded { pattern },
            Reason::Incomplete { pattern, missing } => Self::Incomplete {
                pattern,
                missing: missing.iter().map(|i| i.as_str()).collect(),
            },
        }
    }
}

/// A reference watch is explicit in reports. It preserves signature
/// obligations that the positive assignment index cannot discharge.
enum State {
    Positive(Positive),
    Policy(Policy),
    Reference {
        rows: Rows,
        keys: BTreeSet<Key>,
        counts: BTreeMap<Key, usize>,
    },
}

pub struct Watch {
    pub(crate) view: Rc<View>,
    pub(crate) plan: Plan,
    group: Vec<usize>,
    state: State,
    changes: Changes,
    materialized: std::cell::OnceCell<Rc<Rows>>,
}

fn counts(rows: &Rows, by: &[usize]) -> BTreeMap<Key, usize> {
    let mut out = BTreeMap::new();
    for key in rows.keys.keys() {
        *out.entry(by.iter().map(|&i| key[i].clone()).collect())
            .or_default() += 1;
    }
    out
}

impl Watch {
    pub fn new(view: Rc<View>, plan: Plan, by: &[String]) -> Result<Self> {
        if view.supports().is_none() || view.is_canonical() {
            return Err(err("watch requires a tracked, uncanonicalized snapshot"));
        }
        let group = indices(&plan.columns, by).map_err(err)?;
        let mut changes = Changes::default();
        let state = match policy::classify(&plan)? {
            Mode::Positive => {
                let mut source = Positive::new(view.clone(), plan.clone(), by)?;
                changes = std::mem::take(&mut source.changes);
                State::Positive(source)
            }
            Mode::Partitioned => {
                State::Policy(Policy::new(view.clone(), &plan, &group, &mut changes)?)
            }
            Mode::Reference => {
                let rows = view.evaluate(&plan)?;
                changes
                    .added
                    .extend(rows.keys.keys().map(|key| key.to_vec()));
                changes.reason_changed.extend(rows.rejected.keys().cloned());
                changes.inserted_witnesses = rows.witness_count();
                State::Reference {
                    counts: counts(&rows, &group),
                    keys: rows.keys.keys().map(|key| key.to_vec()).collect(),
                    rows,
                }
            }
        };
        Ok(Self {
            view,
            plan,
            group,
            state,
            changes,
            materialized: Default::default(),
        })
    }

    pub fn advance(&self, view: Rc<View>) -> Result<Self> {
        let (facts, reused_delta) = view.watch_delta.from(&self.view, &view)?;
        let mut changes = Changes {
            completeness_changed: self.view.changed_coverage(&view),
            ..Default::default()
        };
        let state = match &self.state {
            State::Positive(source) => {
                let mut next = source.advance(view.clone(), &facts)?;
                changes = std::mem::take(&mut next.changes);
                changes.completeness_changed = self.view.changed_coverage(&view);
                State::Positive(next)
            }
            State::Policy(policy) => {
                State::Policy(policy.advance(view.clone(), &facts, &self.group, &mut changes)?)
            }
            State::Reference { rows: old, .. } => {
                let rows = view.evaluate(&self.plan)?;
                compare_reference(old, &rows, &mut changes);
                State::Reference {
                    counts: counts(&rows, &self.group),
                    keys: rows.keys.keys().map(|key| key.to_vec()).collect(),
                    rows,
                }
            }
        };
        changes.facts = facts;
        changes.reused_delta = reused_delta;
        Ok(Self {
            view,
            plan: self.plan.clone(),
            group: self.group.clone(),
            state,
            changes,
            materialized: Default::default(),
        })
    }

    pub fn view(&self) -> &View {
        &self.view
    }
    pub fn columns(&self) -> &[String] {
        &self.plan.columns
    }
    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    pub fn strategy(&self) -> &'static str {
        match self.state {
            State::Positive(_) => "positive",
            State::Policy(_) => "partitioned",
            State::Reference { .. } => "reference",
        }
    }
    pub fn fallback(&self) -> Option<&'static str> {
        matches!(self.state, State::Reference { .. })
            .then_some("signature obligations require fresh evaluation")
    }
    pub fn partition(&self) -> &[String] {
        match &self.state {
            State::Policy(p) => &p.partition,
            _ => &[],
        }
    }
    pub fn input_count(&self) -> usize {
        match &self.state {
            State::Policy(p) => p.input_count(),
            State::Positive(_) => 1,
            State::Reference { .. } => 0,
        }
    }
    pub fn incomplete(&self) -> bool {
        match &self.state {
            State::Policy(p) => p.incomplete(),
            State::Positive(_) => false,
            State::Reference { rows, .. } => rows.rejected.values().any(Reason::incomplete),
        }
    }
    pub fn unproven(&self) -> bool {
        matches!(&self.state, State::Reference{rows,..} if !rows.unproven().is_empty())
    }
    pub fn counts(&self) -> &BTreeMap<Key, usize> {
        match &self.state {
            State::Positive(p) => p.counts(),
            State::Policy(p) => p.counts(),
            State::Reference { counts, .. } => counts,
        }
    }
    pub fn keys(&self) -> Box<dyn ExactSizeIterator<Item = &Key> + '_> {
        match &self.state {
            State::Positive(p) => Box::new(p.index.keys.keys()),
            State::Policy(p) => Box::new(p.keys()),
            State::Reference { keys, .. } => Box::new(keys.iter()),
        }
    }
    pub fn witness_count(&self) -> usize {
        match &self.state {
            State::Positive(p) => p.index.size,
            State::Policy(p) => p.size(),
            State::Reference { rows, .. } => rows.witness_count(),
        }
    }
    /// Materialize display traces on demand, using current fact IDs.
    pub fn rows(&self) -> Rows {
        match &self.state {
            State::Positive(p) => p.rows(None),
            State::Policy(p) => p.rows(None),
            State::Reference { rows, .. } => rows.clone(),
        }
    }

    pub fn rejections(&self) -> BTreeMap<&Key, Rejection<'_>> {
        match &self.state {
            State::Positive(_) => BTreeMap::new(),
            State::Policy(p) => p.rejections(),
            State::Reference { rows, .. } => rows
                .rejected
                .iter()
                .map(|(key, reason)| (key, reason.into()))
                .collect(),
        }
    }

    /// Key arity is checked by the caller. Only this key's evidence may
    /// be inspected in the result. Reuse any already materialized traces.
    pub(crate) fn for_explanation(&self, key: &Key) -> Rc<Rows> {
        if let Some(rows) = self.materialized.get() {
            return rows.clone();
        }
        match &self.state {
            State::Positive(p) => Rc::new(p.rows(Some(key))),
            State::Policy(p) => Rc::new(p.rows(Some(key))),
            State::Reference { .. } => self.current(),
        }
    }

    /// Share the resolved traces across consumers of this revision only.
    pub fn current(&self) -> Rc<Rows> {
        self.materialized
            .get_or_init(|| Rc::new(self.rows()))
            .clone()
    }

    pub(crate) fn positive(&self) -> Result<(&Query, &Assignments)> {
        match &self.state {
            State::Positive(p) => Ok((&p.query, &p.index.keys)),
            _ => Err(err("expected positive watched features")),
        }
    }

    pub fn verify(&self) -> Result<()> {
        self.verified_rows().map(|_| ())
    }

    /// Separate saturation and ordinary M3 evaluation. Check both positive
    /// and negative proofs, including hidden groups and completeness contracts.
    pub fn verified_rows(&self) -> Result<Rows> {
        let v = &self.view;
        let fresh = v.rebuilt(true)?;
        if !Delta::between(v, &fresh)?.is_empty() {
            return Err(err("support graph differs from clean saturation"));
        }
        let expected = fresh.evaluate(&self.plan)?;
        let actual = self.rows();
        let keys = self.keys();
        if self.counts() != &counts(&expected, &self.group)
            || self.witness_count() != expected.witness_count()
            || keys.len() != expected.keys.len()
            || keys
                .zip(expected.keys.keys())
                .any(|(key, row)| !key.iter().eq(row))
            || actual.columns != expected.columns
            || actual.predicates != expected.predicates
            || actual.unproven() != expected.unproven()
            || actual.keys.len() != expected.keys.len()
            || actual
                .keys
                .iter()
                .zip(&expected.keys)
                .any(|((_, a), (_, b))| digest(a.iter()) != digest(b.iter()))
        {
            return Err(err(
                "maintained keys, counts or proofs differ from clean evaluation",
            ));
        }
        // Flat positive joins have only the implicit Missing reason.
        if refusal(&actual.fallback) != refusal(&expected.fallback)
            || actual
                .rejected
                .keys()
                .chain(expected.rejected.keys())
                .any(|k| actual.reason(k).map(refusal) != expected.reason(k).map(refusal))
        {
            return Err(err(
                "maintained rejection evidence differs from clean evaluation",
            ));
        }
        Ok(expected)
    }
}

fn compare_reference(before: &Rows, after: &Rows, delta: &mut Changes) {
    for (key, old) in &before.keys {
        let key = key.to_vec();
        if let Some(new) = after.keys.get(&key) {
            if digest(new.iter()) != digest(old.iter()) {
                delta.evidence.insert(key);
            }
            delta.inserted_witnesses += new.len().saturating_sub(old.len());
            delta.deleted_witnesses += old.len().saturating_sub(new.len());
        } else {
            delta.removed.insert(key);
            delta.deleted_witnesses += old.len();
        }
    }
    for (key, new) in &after.keys {
        let key = key.to_vec();
        if !before.keys.contains_key(&key) {
            delta.added.insert(key);
            delta.inserted_witnesses += new.len();
        }
    }
    for key in before.rejected.keys().chain(after.rejected.keys()) {
        if before.reason(key).map(refusal) != after.reason(key).map(refusal) {
            delta.reason_changed.insert(key.clone());
        }
    }
}

#[cfg(test)]
mod sharing_tests {
    use super::*;
    use crate::{
        program::{Engine, Value},
        reason::Regime,
        view::Data,
    };
    use ebo_modules::{Program, Source};
    use oxrdf::GraphName;

    #[test]
    fn a_positive_edit_reuses_untouched_witness_sets() {
        let source = Source::new(
            "watch.ebo",
            ":: = <urn:test:>. goal = pattern(?s){?s p ?o.}.",
        );
        let program = Program::link(source, |_, _| panic!()).unwrap();
        let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| panic!())
            .select("goal")
            .unwrap()
        else {
            panic!()
        };
        let data = Data::load(
            "base.ttl",
            b"<urn:x> <urn:test:p> <urn:a>, <urn:b>. <urn:y> <urn:test:p> <urn:b>.",
        )
        .unwrap();
        let view = View::tracked(
            data.into(),
            Regime::None,
            GraphName::DefaultGraph,
            Default::default(),
        )
        .unwrap();
        let original = Watch::new(view.into(), *plan, &[]).unwrap();
        let edit = Data::load("remove.ttl", b"<urn:y> <urn:test:p> <urn:b>.").unwrap();
        let smaller = original
            .view
            .data
            .remove(&original.view.name, &edit)
            .unwrap();
        let next = original
            .advance(original.view.revise(smaller.into()).unwrap().into())
            .unwrap();
        let (State::Positive(a), State::Positive(b)) = (&original.state, &next.state) else {
            panic!()
        };
        let (key, remaining) = b.index.keys.iter().next().unwrap();
        assert_eq!(remaining.size(), 2);
        assert!(a.index.keys.get(key).unwrap().ptr_eq(remaining));
        original.verify().unwrap();
        next.verify().unwrap();
    }
}
