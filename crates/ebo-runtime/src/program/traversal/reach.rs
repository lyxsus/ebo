//! Least fixed point on a finite graph. Expand each reached vertex once per
//! root. Retain one grounded prefix per predecessor and all of its terminal
//! edge proofs. These are finite supports, not counts of arbitrary walks.
use super::relation::{charge, index};
use crate::{
    Ground,
    algebra::{Proof, Rows},
    view::View,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(super) fn expand(
    view: &View,
    base: &Rows,
    starts: Option<&BTreeSet<Ground>>,
    reflexive: bool,
    carrier: Option<&BTreeSet<Ground>>,
    out: &mut Rows,
    budget: &mut usize,
) -> Result<(), String> {
    let index = index(base);
    let mut active = BTreeSet::new();
    if let Some(set) = carrier {
        if base.keys.keys().flatten().any(|x| !set.contains(x)) {
            return Err("edge falls outside the declared carrier".into());
        }
        active.extend(set.iter().cloned());
    } else {
        active.extend(base.keys.keys().flatten().cloned());
        if reflexive {
            // Every subject in the selected graph is an active resource, even
            // if it has no incident edge for this relationship.
            active.extend(view.facts().map(|f| f.triple[0].clone()));
        }
    }
    for start in starts.unwrap_or(&active) {
        if !active.contains(start) {
            continue;
        }
        charge(budget, 1)?;
        if reflexive {
            out.keys
                .insert(vec![start.clone(), start.clone()], vec![vec![]]);
        }
        let mut queue = VecDeque::from([start]);
        let mut prefix = BTreeMap::<&Ground, Proof>::from([(start, vec![])]);
        while let Some(mid) = queue.pop_front() {
            let Some(neighbors) = index.get(mid) else {
                continue;
            };
            for &(dest, edges) in neighbors {
                for edge in edges {
                    let head = &prefix[mid];
                    charge(budget, head.len() + edge.len())?;
                    let proof: Proof = head.iter().chain(edge).cloned().collect();
                    if let std::collections::btree_map::Entry::Vacant(slot) = prefix.entry(dest) {
                        slot.insert(proof.clone());
                        queue.push_back(dest)
                    }
                    out.keys
                        .entry(vec![start.clone(), dest.clone()])
                        .or_default()
                        .push(proof);
                }
            }
        }
    }
    Ok(())
}
