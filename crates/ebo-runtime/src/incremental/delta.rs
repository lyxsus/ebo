//! Compare direct grounds, including alternative justifications. Then follow
//! their dependents. Neither arena numbering nor the chosen display proof is
//! part of the comparison.
use super::{Result, Row, View, err};
use crate::{
    Ground,
    reason::{Basis, Fact, Regime},
};
use oxrdf::Triple;
use std::{
    cell::OnceCell,
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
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
    pub(crate) fn validate_views(a: &View, b: &View) -> Result<()> {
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
        Ok(())
    }
    // The watch separately invalidates absence decisions on a contract change.
    pub(super) fn facts_between(a: &View, b: &View) -> Result<Self> {
        Self::validate_views(a, b)?;
        // Without rules a fact's only support is its own sources, so the
        // edits between two revisions say where to look.
        if a.profile == Regime::None
            && let Some(touched) = b.data.touched_since(&a.data, &a.name)
        {
            return Ok(Self::at(a, b, touched));
        }
        Self::compare(a, b)
    }
    fn at(a: &View, b: &View, touched: HashSet<&Triple>) -> Self {
        let mut delta = Self::default();
        for triple in touched {
            let row = |f: Fact| f.triple.map(Ground::clone);
            match (a.find(triple), b.find(triple)) {
                (None, Some(new)) => {
                    delta.inserted.insert(row(new));
                }
                (Some(old), None) => {
                    delta.deleted.insert(row(old));
                }
                (Some(old), Some(new)) => {
                    if let (Basis::Asserted(x), Basis::Asserted(y)) = (old.basis(), new.basis())
                        && x.origins != y.origins
                    {
                        delta.evidence.insert(row(new));
                    }
                }
                (None, None) => (),
            }
        }
        delta
    }
    /// Read both graphs whole.
    fn compare(a: &View, b: &View) -> Result<Self> {
        // A clean rebuild normally has the same assertion order. Compare
        // every triple and its origins before allocating two support maps.
        // A different order alone says nothing about the semantic delta.
        if a.profile == Regime::None
            && matches!((a.supports(), b.supports()), (Some([]), Some([])))
            && a.facts().len() == b.facts().len()
            && a.facts().zip(b.facts()).all(|(x, y)| {
                x.triple == y.triple
                    && matches!((x.basis(), y.basis()),
                        (Basis::Asserted(left), Basis::Asserted(right))
                            if left.origins == right.origins)
            })
        {
            return Ok(Self::default());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Data;
    use oxrdf::GraphName;

    fn data(source: &str, triples: &[(u32, u32)]) -> Data {
        let text: String = triples
            .iter()
            .map(|(s, o)| format!("<urn:s{s}> <urn:p> <urn:o{o}> .\n"))
            .collect();
        Data::load(&format!("{source}.ttl"), text.as_bytes()).unwrap()
    }

    #[test]
    fn known_edits_give_the_delta_that_comparing_whole_graphs_gives() {
        let view = |data: &Rc<Data>| {
            View::tracked(
                data.clone(),
                Regime::None,
                GraphName::DefaultGraph,
                Default::default(),
            )
            .unwrap()
        };
        // Few names, so edits often meet facts that are already there.
        let mut seed = 1u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        let all: Vec<_> = (0..40).map(|i| (i % 8, i % 5)).collect();
        let mut revisions = vec![Rc::new(data("start", &all))];
        for step in 0..60 {
            let edit: Vec<_> = (0..1 + next(3)).map(|_| (next(10), next(6))).collect();
            let edit = data(&format!("e{}", step % 7), &edit);
            let last = revisions.last().unwrap();
            let data = if next(2) == 0 {
                last.add(&GraphName::DefaultGraph, &edit)
            } else {
                last.remove(&GraphName::DefaultGraph, &edit)
            };
            revisions.push(Rc::new(data.unwrap()));
        }
        let mut known = 0;
        for (i, before) in revisions.iter().enumerate() {
            for after in revisions[i + 1..].iter().step_by(3) {
                let (a, b) = (view(before), view(after));
                let Some(touched) = after.touched_since(before, &GraphName::DefaultGraph) else {
                    continue;
                };
                known += 1;
                let fast = Delta::at(&a, &b, touched);
                let full = Delta::compare(&a, &b).unwrap();
                assert_eq!(fast.inserted, full.inserted);
                assert_eq!(fast.deleted, full.deleted);
                assert_eq!(fast.evidence, full.evidence);
            }
        }
        assert!(known > 300, "{known}");
    }
}
