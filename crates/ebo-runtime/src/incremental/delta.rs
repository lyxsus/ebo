//! Compare direct grounds, including alternative justifications. Then follow
//! their dependents. Neither arena numbering nor the chosen display proof is
//! part of the comparison.
use super::{Result, Row, View, err};
use crate::{Ground, reason::Basis};
use std::{
    cell::OnceCell,
    collections::{BTreeSet, HashMap, VecDeque},
    rc::{Rc, Weak},
};
type Key<'a> = [&'a Ground; 3];
type Rule<'a> = (&'static str, Vec<Key<'a>>);

struct Supports<'a> {
    origins: Option<&'a [std::rc::Rc<crate::algebra::Origin>]>,
    rules: BTreeSet<Rule<'a>>,
}
#[derive(Clone, Default)]
pub struct Delta {
    pub inserted: BTreeSet<Row>,
    pub deleted: BTreeSet<Row>,
    pub evidence: BTreeSet<Row>,
}

/// A destination can have several consumers, but at most one cached edge.
/// Check the source instance, never its text or visible fact hash. Holding
/// a weak source avoids retaining the chain of previous revisions.
#[derive(Default)]
pub(crate) struct SharedDelta(OnceCell<(Weak<View>, Delta)>);

impl SharedDelta {
    pub fn from(&self, source: &Rc<View>, destination: &Rc<View>) -> Result<(Delta, bool)> {
        if Rc::ptr_eq(source, destination) {
            return Ok((Delta::default(), true));
        }
        let prior = Rc::downgrade(source);
        if let Some((v, d)) = self.0.get()
            && v.ptr_eq(&prior)
            && source.name == destination.name
            && source.profile == destination.profile
        {
            return Ok((d.clone(), true));
        }
        let d = Delta::facts_between(source, destination)?;
        self.0.get_or_init(|| (prior, d.clone()));
        Ok((d, false))
    }
}

fn index<'a>(
    view: &'a View,
    dependents: &mut HashMap<Key<'a>, Vec<Key<'a>>>,
) -> HashMap<Key<'a>, Supports<'a>> {
    let mut facts: HashMap<_, _> = view
        .facts()
        .map(|f| {
            let origins = match f.basis() {
                Basis::Asserted(a) => Some(a.origins.as_slice()),
                _ => None,
            };
            (
                f.triple,
                Supports {
                    origins,
                    rules: BTreeSet::new(),
                },
            )
        })
        .collect();
    for d in view.supports().unwrap() {
        let head = view.fact(d.conclusion).triple;
        let body = d
            .premises
            .iter()
            .map(|&p| {
                let p = view.fact(p).triple;
                dependents.entry(p).or_default().push(head);
                p
            })
            .collect();
        facts.get_mut(&head).unwrap().rules.insert((d.rule, body));
    }
    facts
}

impl Delta {
    pub fn between(a: &View, b: &View) -> Result<Self> {
        if a.changed_coverage(b) {
            return Err(err("expected the same completeness declarations"));
        }
        Self::facts_between(a, b)
    }
    // The watch separately invalidates absence decisions on a contract change.
    pub(super) fn facts_between(a: &View, b: &View) -> Result<Self> {
        if a.name != b.name
            || a.profile != b.profile
            || a.is_canonical()
            || b.is_canonical()
            || a.supports().is_none()
            || b.supports().is_none()
        {
            return Err(err(
                "expected tracked raw views with the same graph and profile",
            ));
        }
        let mut dependents = HashMap::new();
        let old = index(a, &mut dependents);
        let new = index(b, &mut dependents);
        let mut delta = Self::default();
        let mut changed = VecDeque::new();
        for (&key, prior) in &old {
            match new.get(&key) {
                None => {
                    delta.deleted.insert(key.map(Ground::clone));
                }
                Some(next) if prior.origins != next.origins || prior.rules != next.rules => {
                    changed.push_back(key);
                }
                _ => (),
            }
        }
        for &key in new.keys() {
            if !old.contains_key(&key) {
                delta.inserted.insert(key.map(Ground::clone));
            }
        }
        while let Some(key) = changed.pop_front() {
            if !delta.evidence.insert(key.map(Ground::clone)) {
                continue;
            }
            if let Some(edges) = dependents.get(&key) {
                changed.extend(
                    edges
                        .iter()
                        .copied()
                        .filter(|k| old.contains_key(k) && new.contains_key(k)),
                );
            }
        }
        Ok(delta)
    }
    pub fn is_empty(&self) -> bool {
        self.inserted.is_empty() && self.deleted.is_empty() && self.evidence.is_empty()
    }
}
