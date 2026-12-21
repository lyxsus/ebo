//! Compare direct grounds, including alternative justifications. Then follow
//! their dependents. Neither arena numbering nor the chosen display proof is
//! part of the comparison.
use super::{Result, Row, View, err};
use crate::reason::Basis;
use std::collections::{BTreeSet, HashMap, VecDeque};
type Rule<'a> = (&'static str, Vec<&'a Row>);

struct Supports<'a> {
    origins: Option<&'a [std::rc::Rc<crate::algebra::Origin>]>,
    rules: BTreeSet<Rule<'a>>,
}
#[derive(Default)]
pub struct Delta {
    pub inserted: BTreeSet<Row>,
    pub deleted: BTreeSet<Row>,
    pub evidence: BTreeSet<Row>,
}

fn index<'a>(
    view: &'a View,
    dependents: &mut HashMap<&'a Row, Vec<&'a Row>>,
) -> HashMap<&'a Row, Supports<'a>> {
    let mut facts: HashMap<_, _> = view
        .facts()
        .map(|f| {
            let origins = match &f.basis {
                Basis::Asserted(a) => Some(a.origins.as_slice()),
                _ => None,
            };
            (
                &f.triple,
                Supports {
                    origins,
                    rules: BTreeSet::new(),
                },
            )
        })
        .collect();
    for d in view.supports().unwrap() {
        let head = &view.fact(d.conclusion).triple;
        let body = d
            .premises
            .iter()
            .map(|&p| {
                let p = &view.fact(p).triple;
                dependents.entry(p).or_default().push(head);
                p
            })
            .collect();
        facts.get_mut(head).unwrap().rules.insert((d.rule, body));
    }
    facts
}

impl Delta {
    pub fn between(a: &View, b: &View) -> Result<Self> {
        if a.name != b.name
            || a.profile != b.profile
            || a.complete != b.complete
            || a.is_canonical()
            || b.is_canonical()
            || a.supports().is_none()
            || b.supports().is_none()
        {
            return Err(err(
                "expected tracked raw views with the same graph, profile and completeness",
            ));
        }
        let mut dependents = HashMap::new();
        let old = index(a, &mut dependents);
        let new = index(b, &mut dependents);
        let mut delta = Self::default();
        let mut changed = VecDeque::new();
        for (&key, prior) in &old {
            match new.get(key) {
                None => {
                    delta.deleted.insert(key.clone());
                }
                Some(next) if prior.origins != next.origins || prior.rules != next.rules => {
                    changed.push_back(key);
                }
                _ => (),
            }
        }
        for &key in new.keys() {
            if !old.contains_key(key) {
                delta.inserted.insert(key.clone());
            }
        }
        while let Some(key) = changed.pop_front() {
            if !delta.evidence.insert(key.clone()) {
                continue;
            }
            if let Some(edges) = dependents.get(key) {
                changed.extend(
                    edges
                        .iter()
                        .copied()
                        .filter(|k| old.contains_key(*k) && new.contains_key(*k)),
                );
            }
        }
        Ok(delta)
    }
    pub fn is_empty(&self) -> bool {
        self.inserted.is_empty() && self.deleted.is_empty() && self.evidence.is_empty()
    }
}
