//! Split a policy at positive inputs. A column carried by *every* operator is
//! a safe partition key: no compatible join, blocker or distinct group spans
//! two different values. With no shared key, use one explicit partition.
use super::{
    Changes, Delta, Key, MAX_PROOF_STEPS, PROOF_LIMIT, Plan, Result, Rows, View, err,
    positive::Positive,
    proof::{self, Recipe},
};
use crate::algebra::{Operation, Operator, Proof, Proofs, Reason, indices, select};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Mode {
    Positive,
    Partitioned,
    Reference,
}

pub(super) fn classify(plan: &Plan) -> Result<Mode> {
    fn visit(plan: &Plan, depth: usize, left: &mut usize) -> Result<Mode> {
        if depth >= 96 || *left == 0 {
            return Err(err("watch plan exceeds the composition budget"));
        }
        *left -= 1;
        let mut child = |p: &Plan| visit(p, depth + 1, left);
        Ok(match plan.op.as_ref() {
            Operation::Leaf { contracts, .. } if contracts.is_empty() => Mode::Positive,
            Operation::Leaf { .. } => Mode::Reference,
            Operation::Project(p, _) => child(p)?,
            Operation::Combine(op, l, r) => {
                let both = child(l)?.max(child(r)?);
                if *op == Operator::Join {
                    both
                } else {
                    both.max(Mode::Partitioned)
                }
            }
            Operation::AtLeast { input, .. } => child(input)?.max(Mode::Partitioned),
        })
    }
    visit(plan, 0, &mut 16384)
}

enum Node {
    Input(usize),
    Project(Box<Node>, Vec<usize>),
    Combine(Operator, Box<Node>, Box<Node>, String),
    AtLeast(Box<Node>, usize, Vec<usize>, usize),
}

#[derive(Default)]
struct Builder {
    inputs: Vec<Plan>,
    partition: Vec<String>,
}

impl Builder {
    fn compile(&mut self, plan: &Plan, grouped_input: bool) -> Result<Node> {
        self.partition.retain(|n| plan.columns.contains(n));
        // Grouping discards definite missing inputs. Here it is safe to fuse
        // a whole positive subtree, retaining private slots for every work.
        if matches!(&*plan.op, Operation::Leaf { .. })
            || (grouped_input && classify(plan)? == Mode::Positive)
        {
            let id = self
                .inputs
                .iter()
                .position(|p| Rc::ptr_eq(&p.op, &plan.op))
                .unwrap_or_else(|| {
                    self.inputs.push(plan.clone());
                    self.inputs.len() - 1
                });
            return Ok(Node::Input(id));
        }
        let mut child = |p, group| self.compile(p, group).map(Box::new);
        Ok(match plan.op.as_ref() {
            Operation::Project(p, slots) => Node::Project(child(p, false)?, slots.clone()),
            Operation::Combine(op, l, r) => {
                Node::Combine(*op, child(l, false)?, child(r, false)?, r.label.clone())
            }
            Operation::AtLeast {
                input,
                required,
                by,
                distinct,
            } => Node::AtLeast(child(input, true)?, *required, by.clone(), *distinct),
            Operation::Leaf { .. } => unreachable!("input"),
        })
    }
}

type Buckets = BTreeMap<Key, Rc<BTreeSet<Key>>>;

struct Inputs {
    sources: Vec<Positive>,
    buckets: Vec<Rc<Buckets>>,
}

impl Inputs {
    fn update(&mut self) -> BTreeSet<Key> {
        let mut dirty = BTreeSet::new();
        for (source, index) in self.sources.iter().zip(&mut self.buckets) {
            let delta = &source.changes;
            dirty.extend(delta.evidence.iter().map(|key| source.group(key)));
            if delta.added.is_empty() && delta.removed.is_empty() {
                continue;
            }
            let index = Rc::make_mut(index);
            for key in &delta.removed {
                let group = source.group(key);
                let bucket = Rc::make_mut(index.get_mut(&group).expect("previous key indexed"));
                bucket.remove(key);
                if bucket.is_empty() {
                    index.remove(&group);
                }
                dirty.insert(group);
            }
            for key in &delta.added {
                let group = source.group(key);
                Rc::make_mut(index.entry(group.clone()).or_default()).insert(key.clone());
                dirty.insert(group);
            }
        }
        dirty
    }

    fn slice(&self, id: usize, group: Option<&Key>) -> Rows<Rc<Recipe>> {
        let input = &self.sources[id];
        let mut rows = Rows::new(input.plan.columns.clone());
        rows.predicates = input.predicates();
        let mut found = BTreeMap::new();
        if let Some(keys) = group.and_then(|g| self.buckets[id].get(g)) {
            for key in keys.iter() {
                let proofs = input.index.keys[key]
                    .iter()
                    .map(|values| {
                        (0..input.query.bodies.len())
                            .map(|body| {
                                Rc::new(Recipe::Body {
                                    input: id,
                                    body,
                                    values: values.clone(),
                                })
                            })
                            .collect()
                    })
                    .collect();
                found.insert(key.clone(), proofs);
            }
        }
        rows.keys = found.into();
        rows
    }
}

impl Node {
    fn evaluate(
        &self,
        inputs: &Inputs,
        group: Option<&Key>,
        cost: &mut usize,
    ) -> Result<Rows<Rc<Recipe>>> {
        let mut eval = |n: &Node| n.evaluate(inputs, group, cost);
        let rows = match self {
            Self::Input(id) => inputs.slice(*id, group),
            Self::Project(input, slots) => eval(input)?.hide(slots),
            Self::AtLeast(input, required, by, distinct) => {
                eval(input)?.group(*required, by, *distinct)
            }
            Self::Combine(op, left, right, label) => {
                let left = eval(left)?;
                let right = eval(right)?;
                let view = &inputs.sources[0].view;
                left.combine_with(
                    *op,
                    &right,
                    label,
                    Some(if view.paths_closed {
                        &right.predicates
                    } else {
                        &view.complete
                    }),
                )
                .map_err(err)?
            }
        };
        // Bound the combined work of all partitions, including products and
        // rejected witnesses. A partition must never reset the proof budget.
        proof::charge(&rows, cost)?;
        Ok(rows)
    }
}

struct Partition {
    output: Rows<Rc<Recipe>>,
    cost: usize,
}

#[derive(Default, Clone)]
struct Cache {
    groups: BTreeMap<Key, Rc<Partition>>,
    keys: BTreeSet<Key>,
    counts: BTreeMap<Key, usize>,
    size: usize,
    cost: usize,
    incomplete: usize,
}

pub(super) struct Policy {
    expr: Rc<Node>,
    inputs: Inputs,
    empty: Rc<Rows<Rc<Recipe>>>,
    pub partition: Vec<String>,
    slots: Vec<usize>,
    cache: Rc<Cache>,
}

impl Policy {
    pub fn new(view: Rc<View>, plan: &Plan, by: &[usize], changes: &mut Changes) -> Result<Self> {
        let mut builder = Builder {
            partition: plan.columns.clone(),
            ..Default::default()
        };
        let expr = Rc::new(builder.compile(plan, false)?);
        let mut inputs = Inputs {
            buckets: vec![Rc::default(); builder.inputs.len()],
            sources: builder
                .inputs
                .into_iter()
                .map(|p| Positive::new(view.clone(), p, &builder.partition))
                .collect::<Result<_>>()?,
        };
        let dirty = inputs.update();
        let empty = Rc::new(expr.evaluate(&inputs, None, &mut 0)?);
        let mut policy = Self {
            expr,
            inputs,
            empty,
            slots: indices(&plan.columns, &builder.partition).map_err(err)?,
            partition: builder.partition,
            cache: Rc::default(),
        };
        policy.refresh(dirty, by, changes)?;
        Ok(policy)
    }

    pub fn advance(
        &self,
        view: Rc<View>,
        delta: &Delta,
        by: &[usize],
        changes: &mut Changes,
    ) -> Result<Self> {
        let mut inputs = Inputs {
            buckets: self.inputs.buckets.clone(),
            sources: self
                .inputs
                .sources
                .iter()
                .map(|s| s.advance(view.clone(), delta))
                .collect::<Result<_>>()?,
        };
        let mut dirty = inputs.update();
        if changes.completeness_changed {
            dirty.extend(self.cache.groups.keys().cloned());
        }
        let mut next = Self {
            expr: self.expr.clone(),
            inputs,
            empty: self.empty.clone(),
            partition: self.partition.clone(),
            slots: self.slots.clone(),
            cache: self.cache.clone(),
        };
        next.refresh(dirty, by, changes)?;
        Ok(next)
    }

    fn refresh(&mut self, dirty: BTreeSet<Key>, by: &[usize], changes: &mut Changes) -> Result<()> {
        changes.partitions_evaluated = dirty.len();
        changes.partitions_reused = self.cache.groups.len();
        if dirty.is_empty() {
            return Ok(());
        }
        let cache = Rc::make_mut(&mut self.cache);
        for group in &dirty {
            if let Some(old) = cache.groups.get(group) {
                changes.partitions_reused -= 1;
                cache.cost -= old.cost;
                cache.incomplete -= unresolved(&old.output);
            }
        }
        for group in dirty {
            let previous = cache.groups.remove(&group);
            let before = previous.as_ref().map_or(&*self.empty, |v| &v.output);
            let mut cost = 0;
            let output = self.expr.evaluate(&self.inputs, Some(&group), &mut cost)?;
            cache.cost += cost;
            if cache.cost > MAX_PROOF_STEPS {
                return Err(err(PROOF_LIMIT));
            }
            cache.incomplete += unresolved(&output);
            compare(before, &output, &self.inputs.sources, changes);
            cache.size -= before.witness_count();
            cache.size += output.witness_count();
            if self
                .inputs
                .buckets
                .iter()
                .any(|index| index.contains_key(&group))
            {
                cache
                    .groups
                    .insert(group, Rc::new(Partition { output, cost }));
            }
        }
        for key in &changes.removed {
            cache.keys.remove(key);
            let group = select(key, by);
            let count = cache.counts.get_mut(&group).unwrap();
            *count -= 1;
            if *count == 0 {
                cache.counts.remove(&group);
            }
        }
        for key in &changes.added {
            cache.keys.insert(key.clone());
            *cache.counts.entry(select(key, by)).or_default() += 1;
        }
        Ok(())
    }
    pub fn rows(&self, key: Option<&Key>) -> Rows {
        let mut out = proof::empty(&self.empty, &self.inputs.sources);
        let mut keys = BTreeMap::new();
        if let Some(key) = key {
            let group = select(key, &self.slots);
            if let Some(part) = self.cache.groups.get(&group) {
                proof::extend(
                    &mut out,
                    &mut keys,
                    &part.output,
                    &self.inputs.sources,
                    Some(key),
                );
            }
        } else {
            for part in self.cache.groups.values() {
                proof::extend(
                    &mut out,
                    &mut keys,
                    &part.output,
                    &self.inputs.sources,
                    None,
                );
            }
        }
        out.keys = keys.into();
        out
    }
    pub fn rejected(&self) -> impl Iterator<Item = (&Key, &Reason<Rc<Recipe>>)> {
        self.cache
            .groups
            .values()
            .flat_map(|part| part.output.rejected.iter())
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &Key> {
        self.cache.keys.iter()
    }
    pub fn counts(&self) -> &BTreeMap<Key, usize> {
        &self.cache.counts
    }
    pub fn size(&self) -> usize {
        self.cache.size
    }
    pub fn incomplete(&self) -> bool {
        self.cache.incomplete > 0
    }
    pub fn input_count(&self) -> usize {
        self.inputs.sources.len()
    }
}

fn unresolved(rows: &Rows<Rc<Recipe>>) -> usize {
    rows.rejected.values().filter(|r| r.incomplete()).count()
}

fn compare(
    old: &Rows<Rc<Recipe>>,
    new: &Rows<Rc<Recipe>>,
    inputs: &[Positive],
    delta: &mut Changes,
) {
    for (key, before) in &old.keys {
        let key = key.to_vec();
        if !new.keys.contains_key(&key) {
            delta.removed.insert(key);
            delta.deleted_witnesses += before.len();
        }
    }
    for (key, after) in &new.keys {
        let key = key.to_vec();
        if let Some(before) = old.keys.get(&key) {
            if !before.iter().eq(after.iter()) {
                let bag = |proofs: Proofs<Rc<Recipe>>| {
                    let mut result = BTreeMap::<Proof<Rc<Recipe>>, usize>::new();
                    for proof in proofs.to_vec() {
                        *result.entry(proof).or_default() += 1;
                    }
                    result
                };
                let (a, b) = (bag(before), bag(after));
                if a != b {
                    delta.evidence.insert(key.clone());
                    let kept: usize = a.iter().map(|(p, n)| n.min(b.get(p).unwrap_or(&0))).sum();
                    delta.deleted_witnesses += before.len() - kept;
                    delta.inserted_witnesses += after.len() - kept;
                }
            }
            if proof::touched(after.steps(), inputs) {
                delta.evidence.insert(key);
            }
        } else {
            delta.added.insert(key);
            delta.inserted_witnesses += after.len();
        }
    }
    for (k, r) in &new.rejected {
        if old.rejected.get(k) != Some(r) || proof::reason_touched(r, inputs) {
            delta.reason_changed.insert(k.clone());
        }
    }
    delta.reason_changed.extend(
        old.rejected
            .keys()
            .filter(|k| !new.rejected.contains_key(*k))
            .cloned(),
    );
}
