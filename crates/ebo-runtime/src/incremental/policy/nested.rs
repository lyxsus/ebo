//! Keep the body count and proof identity for each partition used by a
//! nested threshold. The existing membership index holds the actual keys.
use super::{
    BTreeMap, BTreeSet, Inputs, Key, Node, Positive, Recipe, RedBlackTreeMap, Rows, select,
};
use crate::algebra::{Groups, Reason};
use std::rc::Rc;

#[derive(Default, Clone)]
struct Weight {
    assignments: usize,
    version: u64,
}

#[derive(Default)]
pub(super) struct Summary {
    weights: RedBlackTreeMap<Key, Weight>,
    origins: BTreeSet<Key>,
}

impl Summary {
    fn advance(old: Option<(&Self, &Positive)>, source: &Positive) -> Self {
        let mut weights = old
            .map(|(summary, _)| summary.weights.clone())
            .unwrap_or_default();
        let mut origins = BTreeSet::new();
        let changes = &source.changes;
        // Add before removing so even replacing every member in one edit
        // keeps a surviving bucket's version distinct from its predecessor.
        for key in changes
            .added
            .iter()
            .chain(&changes.evidence)
            .chain(&changes.removed)
        {
            let group = source.group(key);
            let previous = old.and_then(|(_, prior)| prior.index.keys.get(key));
            let current = source.index.keys.get(key);
            if let (Some(a), Some(b)) = (previous, current)
                && (a.ptr_eq(b) || a == b)
            {
                origins.insert(group);
                continue;
            }
            let mut weight = weights.get(&group).cloned().unwrap_or_default();
            weight.assignments -= previous.map_or(0, |a| a.size());
            weight.assignments += current.map_or(0, |a| a.size());
            // Only adjacent revisions are compared. The proof limit bounds
            // the number of changes in a single advance well below 2^64.
            weight.version = weight.version.wrapping_add(1);
            if weight.assignments == 0 {
                weights.remove_mut(&group);
            } else {
                weights.insert_mut(group, weight);
            }
        }
        Self { weights, origins }
    }
}

impl Node {
    // The group is the entire partition. Each public key then contributes
    // one distinct value, possibly backed by several private assignments.
    pub(super) fn direct_input(&self, sources: &[Positive]) -> Option<usize> {
        let Node::AtLeast(input, _, by, distinct) = self else {
            return None;
        };
        let Node::Input(id) = **input else {
            return None;
        };
        let source = &sources[id];
        (*by == source.query.group
            && by.len() + 1 == source.plan.columns.len()
            && !by.contains(distinct))
        .then_some(id)
    }

    pub(super) fn index_nested(&self, inputs: &mut Inputs) {
        let mut child = |node: &Node| {
            if let Some(id) = node.direct_input(&inputs.sources) {
                inputs
                    .nested
                    .entry(id)
                    .or_insert_with(|| Summary::advance(None, &inputs.sources[id]));
            } else {
                node.index_nested(inputs);
            }
        };
        match self {
            Node::Input(_) => (),
            Node::AtLeast(input, ..) | Node::Project(input, _) => child(input),
            Node::Combine(_, l, r, _) => {
                child(l);
                child(r);
            }
        }
    }
}

impl Inputs {
    pub(super) fn advance_nested(&self, sources: &[Positive]) -> BTreeMap<usize, Summary> {
        self.nested
            .iter()
            .map(|(&id, old)| {
                (
                    id,
                    Summary::advance(Some((old, &self.sources[id])), &sources[id]),
                )
            })
            .collect()
    }

    pub(in crate::incremental) fn origins_changed(&self, input: usize, group: &Key) -> bool {
        self.nested[&input].origins.contains(group)
    }

    pub(in crate::incremental) fn group_proofs(
        &self,
        id: usize,
        key: &Key,
        distinct: usize,
    ) -> Groups {
        let source = &self.sources[id];
        self.buckets[id][key]
            .iter()
            .map(|member| {
                (
                    member[distinct].clone(),
                    source.proofs(&source.index.keys[member]),
                )
            })
            .collect()
    }

    pub(super) fn accepted(
        &self,
        id: usize,
        group: &Key,
        required: usize,
        by: &[usize],
        distinct: usize,
    ) -> Option<(Rows<Rc<Recipe>>, usize)> {
        let members = self.buckets[id].get(group)?;
        if members.size() < required {
            return None;
        }
        let source = &self.sources[id];
        let weight = &self.nested[&id].weights[group];
        let steps = weight.assignments.saturating_mul(source.query.bodies.len());
        let recipe = Rc::new(Recipe::Indexed {
            input: id,
            group: group.clone(),
            distinct,
            required,
            version: weight.version,
            steps,
        });
        let mut rows = Rows::new(select(&source.plan.columns, by));
        rows.predicates = source.predicates();
        rows.keys = BTreeMap::from([(group.clone(), vec![vec![recipe]])]).into();
        rows.fallback = Reason::Count {
            column: source.plan.columns[distinct].clone(),
            required,
            groups: Groups::new(),
        };
        Some((rows, steps))
    }
}
