//! A root atLeast over a positive input can count a bucket directly when
//! the group and distinct columns form the entire public key. Private
//! assignments are evidence for a member and never add to its count.
use super::{
    BTreeMap, BTreeSet, Buckets, Changes, Inputs, Key, MAX_PROOF_STEPS, Node, PROOF_LIMIT,
    Positive, Reason, Rejection, Result, Rows, err,
};
use crate::algebra::{Evidence, Step};

pub(super) struct Threshold<'a> {
    source: &'a Positive,
    buckets: &'a Buckets,
    distinct: usize,
    required: usize,
}

impl<'a> Threshold<'a> {
    pub(super) fn new(expr: &Node, inputs: &'a Inputs) -> Option<Self> {
        let Node::AtLeast(_, required, _, distinct) = expr else {
            return None;
        };
        let id = expr.direct_input(&inputs.sources)?;
        let source = &inputs.sources[id];
        Some(Self {
            source,
            buckets: &inputs.buckets[0],
            distinct: *distinct,
            required: *required,
        })
    }

    pub(super) fn update(
        &self,
        old: Option<&Inputs>,
        dirty: BTreeSet<Key>,
        changes: &mut Changes,
    ) -> Result<()> {
        // As in proof::charge, count the positive bodies at both nodes and
        // one extra step per group for its proof or its rejection.
        if proof_cost(
            self.source.index.size,
            self.source.query.bodies.len(),
            self.buckets.size(),
        ) > MAX_PROOF_STEPS
        {
            return Err(err(PROOF_LIMIT));
        }
        changes.partitions_evaluated = dirty.len();
        changes.partitions_reused = old.map_or(0, |p| p.buckets[0].size());

        // A retained group has one witness. Its recipe changes when members
        // or their private assignments change. A new origin alone only
        // changes the evidence behind that recipe.
        let mut replaced = BTreeSet::new();
        if let Some(old) = old {
            let delta = &self.source.changes;
            for key in delta.added.iter().chain(&delta.removed) {
                replaced.insert(self.source.group(key));
            }
            for key in &delta.evidence {
                let before = &old.sources[0].index.keys[key];
                let after = &self.source.index.keys[key];
                if !before.ptr_eq(after) && before != after {
                    replaced.insert(self.source.group(key));
                }
            }
        }

        for group in dirty {
            let before = old
                .and_then(|p| p.buckets[0].get(&group))
                .map_or(0, |b| b.size());
            let after = self.buckets.get(&group).map_or(0, |b| b.size());
            changes.partitions_reused -= usize::from(before != 0);
            if (0 < before && before < self.required) || (0 < after && after < self.required) {
                changes.reason_changed.insert(group.clone());
            }
            match (before >= self.required, after >= self.required) {
                (false, true) => {
                    changes.added.insert(group);
                    changes.inserted_witnesses += 1;
                }
                (true, false) => {
                    changes.removed.insert(group);
                    changes.deleted_witnesses += 1;
                }
                (true, true) => {
                    if replaced.contains(&group) {
                        changes.deleted_witnesses += 1;
                        changes.inserted_witnesses += 1;
                    }
                    changes.evidence.insert(group);
                }
                _ => {}
            }
        }
        if changes.completeness_changed {
            changes.partitions_evaluated += changes.partitions_reused;
            changes.partitions_reused = 0;
        }
        Ok(())
    }

    pub(super) fn rejections(&self) -> BTreeMap<&'a Key, Rejection<'a>> {
        self.buckets
            .iter()
            .filter(|(_, members)| members.size() < self.required)
            .map(|(key, members)| {
                (
                    key,
                    Rejection::InsufficientCount {
                        column: &self.source.plan.columns[self.distinct],
                        required: self.required,
                        count: members.size(),
                    },
                )
            })
            .collect()
    }

    pub(super) fn materialize(&self, out: &mut Rows, selected: Option<&Key>) {
        let mut keys = BTreeMap::new();
        let column = &self.source.plan.columns[self.distinct];
        let mut emit = |key: &Key, members: &rpds::RedBlackTreeSet<Key>| {
            let groups = members
                .iter()
                .map(|member| {
                    let proofs = self.source.proofs(&self.source.index.keys[member]);
                    (member[self.distinct].clone(), proofs)
                })
                .collect();
            if members.size() >= self.required {
                let step = Step::group(column.clone(), self.required, groups);
                keys.insert(key.clone(), vec![vec![step]]);
            } else {
                out.rejected.insert(
                    key.clone(),
                    Reason::Count {
                        column: column.clone(),
                        required: self.required,
                        groups,
                    },
                );
            }
        };
        if let Some(key) = selected {
            if let Some(members) = self.buckets.get(key) {
                emit(key, members);
            }
        } else {
            for (key, members) in self.buckets {
                emit(key, members);
            }
        }
        out.keys = keys.into();
    }
}

fn proof_cost(assignments: usize, bodies: usize, groups: usize) -> usize {
    assignments
        .saturating_mul(bodies)
        .saturating_mul(2)
        .saturating_add(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_includes_each_nested_body_and_the_group_or_rejection() {
        let limit = MAX_PROOF_STEPS;
        assert_eq!(proof_cost((limit - 4) / 4, 2, 4), limit);
        assert_eq!(proof_cost((limit - 4) / 4, 2, 5), limit + 1);
        assert!(proof_cost(usize::MAX, 2, 2) > limit);
    }
}
