//! Turn the witnesses of an ordinary evaluation into kernel steps. A mistake
//! here can only lose a proof, because every certificate is checked again.
use super::{
    Instruction, Part, Question, Result,
    lower::{GraphKind, GraphNode, Lowered, Root, RowKind, RowNode, ViewNode, blank},
    pick,
};
use crate::{
    Ground,
    algebra::{Assertion, Step},
    logic::Justification,
    program::Value,
    reason::{Basis, Trace},
};
use ebo_kernel::{Atom, MAX_STEPS, Term};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Fact = (u32, Vec<u32>);
/// One way to read a prefix of a witness: its length, row and last step.
pub(super) type Reading = (usize, Vec<u32>, u32);

pub(super) struct Writer<'a> {
    lowered: &'a Lowered,
    steps: Vec<(Instruction, Fact)>,
    known: HashMap<Fact, u32>,
    /// Blank nodes get fresh labels in each run. These are the ones of the
    /// evaluated witness, with their numbers here.
    blanks: HashMap<Ground, u32>,
}

pub fn proofs(
    lowered: &Lowered,
    question: &Question,
    value: &Value,
) -> Result<Vec<Vec<Instruction>>> {
    let lost = || "a witness of this result has no replay in the proof kernel".to_string();
    let mut out: Vec<Vec<Instruction>> = Vec::new();
    match (&question.0, value, &lowered.root) {
        (
            Part::Why(_, asked),
            Value::Explanation {
                negative: false,
                rows,
                key,
            },
            Root::Rows(node),
        ) if *asked == **key => {
            let goal: Vec<_> = lowered
                .goal
                .terms
                .iter()
                .map(|t| match t {
                    Term::Constant(c) => *c,
                    Term::Slot(_) => unreachable!("goals are ground"),
                })
                .collect();
            let mut total = 0;
            let mut seen = BTreeSet::new();
            for proof in rows
                .keys
                .get(key)
                .into_iter()
                .flat_map(|proofs| proofs.iter())
            {
                let mut w = Writer::new(lowered, proof);
                let (_, _, step) = w
                    .rows(node, proof, 0)
                    .into_iter()
                    .find(|(end, row, _)| *end == proof.len() && *row == goal)
                    .ok_or_else(lost)?;
                let (proof, matches) = w.finish(step);
                // Two readings of one match are one witness to the verifier.
                if !seen.insert(matches) {
                    continue;
                }
                total += proof.len();
                if total > MAX_STEPS {
                    // One checked witness proves the row. Keep those that fit.
                    if out.is_empty() {
                        return Err("proof step budget exceeded".into());
                    }
                    break;
                }
                out.push(proof);
            }
        }
        (Part::Evidence(_, asked), Value::Evidence(e), Root::Fact(node)) if *asked == e.goal => {
            let Some(id) = e.id else {
                return Ok(out);
            };
            let mut w = Writer::new(lowered, &[]);
            let step = w
                .concluded(
                    node,
                    &Justification {
                        run: e.owner.clone(),
                        id,
                    },
                )
                .ok_or_else(lost)?;
            out.push(w.finish(step).0);
        }
        _ => return Err("expected the result of why or evidenceFor".into()),
    }
    Ok(out)
}

impl<'a> Writer<'a> {
    pub(super) fn new(lowered: &'a Lowered, proof: &[Step]) -> Self {
        let mut writer = Self {
            lowered,
            steps: Vec::new(),
            known: HashMap::new(),
            blanks: HashMap::new(),
        };
        writer.identify(proof);
        writer
    }

    fn identify(&mut self, proof: &[Step]) {
        for step in proof {
            if let Step::Group(group) = step {
                group
                    .groups
                    .values()
                    .flatten()
                    .for_each(|p| self.identify(p));
            }
            for a in step.body().into_iter().flat_map(|m| m.paths()).flatten() {
                if ![0, 2].iter().any(|&i| blank(&a.triple[i])) {
                    continue;
                }
                let Some(fact) = self.lowered.counterpart(&a) else {
                    continue;
                };
                for i in [0, 2] {
                    if blank(&a.triple[i]) {
                        self.blanks.insert(a.triple[i].clone(), fact[i]);
                    }
                }
            }
        }
    }

    pub(super) fn id(&self, term: &Ground) -> Option<u32> {
        self.lowered
            .terms
            .lookup(term)
            .or_else(|| self.blanks.get(term).copied())
    }

    fn triple(&self, t: [&Ground; 3]) -> Option<[u32; 3]> {
        let [s, p, o] = t;
        Some([self.id(s)?, self.id(p)?, self.id(o)?])
    }

    fn push(&mut self, op: Instruction, fact: Fact) -> u32 {
        if let Some(&step) = self.known.get(&fact) {
            return step;
        }
        let step = self.steps.len() as u32;
        self.known.insert(fact.clone(), step);
        self.steps.push((op, fact));
        step
    }

    pub(super) fn apply(&mut self, rule: u32, inputs: Vec<u32>) -> Option<u32> {
        let r = &self.lowered.rules[rule as usize];
        if r.body.len() != inputs.len() {
            return None;
        }
        let mut env = BTreeMap::new();
        for (atom, input) in r.body.iter().zip(&inputs) {
            let (relation, row) = &self.steps[*input as usize].1;
            if *relation != atom.relation || row.len() != atom.terms.len() {
                return None;
            }
            for (t, v) in atom.terms.iter().zip(row) {
                let same = match t {
                    Term::Constant(c) => c == v,
                    Term::Slot(i) => env.entry(*i).or_insert(*v) == v,
                };
                if !same {
                    return None;
                }
            }
        }
        let row = instance(&r.head, &env)?;
        let fact = (r.head.relation, row);
        Some(self.push(Instruction::Apply { rule, inputs }, fact))
    }

    /// Keep the steps that the root needs. Failed readings leave others.
    /// Also return the complete pattern matches among them.
    pub(super) fn finish(self, root: u32) -> (Vec<Instruction>, BTreeSet<Fact>) {
        let mut keep = vec![false; self.steps.len()];
        keep[root as usize] = true;
        for i in (0..=root as usize).rev() {
            if keep[i]
                && let Instruction::Apply { inputs, .. } = &self.steps[i].0
            {
                inputs.iter().for_each(|&n| keep[n as usize] = true);
            }
        }
        let mut place = vec![0; self.steps.len()];
        let mut out = Vec::new();
        let mut matches = BTreeSet::new();
        for (i, (mut op, fact)) in self.steps.into_iter().enumerate() {
            if !keep[i] {
                continue;
            }
            if let Instruction::Apply { inputs, .. } = &mut op {
                inputs.iter_mut().for_each(|n| *n = place[*n as usize]);
            }
            place[i] = out.len() as u32;
            out.push(op);
            if self.lowered.joins.contains_key(&fact.0) {
                matches.insert(fact);
            }
        }
        (out, matches)
    }

    fn stated(&mut self, node: &GraphNode, a: &Assertion) -> Option<u32> {
        let row = self.triple(a.triple.each_ref())?;
        if let Some(&step) = self.known.get(&(node.relation, row.to_vec())) {
            return Some(step);
        }
        match &node.kind {
            GraphKind::Source(graph) => {
                let fact = *self.lowered.sources[*graph].index.get(&row)?;
                Some(self.push(
                    Instruction::Assume {
                        graph: *graph as u32,
                        fact,
                    },
                    (node.relation, row.to_vec()),
                ))
            }
            GraphKind::Union(parts, rules) => parts.iter().zip(rules).find_map(|(part, rule)| {
                let step = self.stated(part, a)?;
                self.apply(*rule, vec![step])
            }),
            GraphKind::Concluded { .. } => a
                .origins
                .iter()
                .filter_map(|o| o.proof.as_ref())
                .find_map(|j| self.concluded(node, j)),
        }
    }

    /// Facts of a derivation are numbered in dependency order.
    fn concluded(&mut self, node: &GraphNode, j: &Justification) -> Option<u32> {
        let GraphKind::Concluded {
            view,
            policy,
            lift,
            clauses,
        } = &node.kind
        else {
            return None;
        };
        if j.run.policy != *policy {
            return None;
        }
        let mut steps = HashMap::new();
        for id in j.run.result.ancestors(j.id, false) {
            let step = if let Some(a) = j.run.assertion(id) {
                let input = self.stated(&view.graph, a)?;
                self.apply(*lift, vec![input])?
            } else {
                let firing = j.run.result.supports[id].first()?;
                let inputs = firing.inputs.iter().map(|i| steps[i]).collect();
                self.apply(clauses + firing.rule as u32, inputs)?
            };
            steps.insert(id, step);
        }
        steps.get(&j.id).copied()
    }

    /// The single root of a trace, established in the given view.
    pub(super) fn visible(&mut self, view: &ViewNode, trace: &Trace) -> Option<u32> {
        let mut steps = HashMap::new();
        for (id, fact) in trace.steps() {
            let step = match fact.basis() {
                Basis::Asserted(a) => {
                    let step = self.stated(&view.graph, a)?;
                    match view.lift {
                        Some(rule) => self.apply(rule, vec![step])?,
                        None => step,
                    }
                }
                Basis::Derived { rule, premises } => {
                    let row = self.triple(fact.triple)?.to_vec();
                    let inputs: Vec<_> = premises.iter().map(|p| steps[p]).collect();
                    // Some rules of the table share one name.
                    view.rules
                        .iter()
                        .filter(|(name, _)| *name == rule)
                        .find_map(|(_, r)| {
                            let step = self.apply(*r, inputs.clone())?;
                            (self.steps[step as usize].1.1 == row).then_some(step)
                        })?
                }
            };
            steps.insert(id, step);
        }
        let [root] = trace.roots() else { return None };
        steps.get(root).copied()
    }

    /// A witness lists its steps from left to right without the operations
    /// around them. A union can read one prefix in several ways.
    pub(super) fn rows(&mut self, node: &RowNode, proof: &[Step], at: usize) -> Vec<Reading> {
        let mut out = self.readings(node, proof, at);
        out.sort_unstable();
        out.dedup_by(|a, b| (a.0, &a.1) == (b.0, &b.1));
        out
    }

    pub(super) fn done(&self, end: usize, step: Option<u32>) -> Option<Reading> {
        let step = step?;
        Some((end, self.steps[step as usize].1.1.clone(), step))
    }

    fn readings(&mut self, node: &RowNode, proof: &[Step], at: usize) -> Vec<Reading> {
        match &node.kind {
            RowKind::Leaf {
                view,
                variables,
                atoms,
                join,
                project,
                ..
            } => {
                let step = self.leaf(view, variables, atoms.len(), *join, *project, proof.get(at));
                self.done(at + 1, step).into_iter().collect()
            }
            RowKind::Project { input, rule, .. } => self
                .rows(input, proof, at)
                .into_iter()
                .filter_map(|(end, _, step)| {
                    let step = self.apply(*rule, vec![step]);
                    self.done(end, step)
                })
                .collect(),
            RowKind::Union(parts, rules) => {
                let mut out = Vec::new();
                for (part, rule) in parts.iter().zip(rules) {
                    for (end, _, step) in self.rows(part, proof, at) {
                        let step = self.apply(*rule, vec![step]);
                        out.extend(self.done(end, step));
                    }
                }
                out
            }
            RowKind::Join([left, right], rule) => {
                let mut out = Vec::new();
                for (middle, _, a) in self.rows(left, proof, at) {
                    for (end, _, b) in self.rows(right, proof, middle) {
                        let step = self.apply(*rule, vec![a, b]);
                        out.extend(self.done(end, step));
                    }
                }
                out
            }
            RowKind::Except {
                left,
                exclusion,
                shared,
                marked,
                rule,
            } => {
                let mut out = Vec::new();
                for (mut end, row, a) in self.rows(left, proof, at) {
                    if *marked {
                        if !matches!(proof.get(end), Some(Step::Absent(_))) {
                            continue;
                        }
                        end += 1;
                    }
                    let values = pick(&row, shared);
                    let relation = self.lowered.exclusions[*exclusion].relation;
                    let gap = self.push(
                        Instruction::Absent {
                            exclusion: *exclusion as u32,
                            values: values.clone(),
                        },
                        (relation, values),
                    );
                    let step = self.apply(*rule, vec![a, gap]);
                    out.extend(self.done(end, step));
                }
                out
            }
            RowKind::AtLeast {
                input,
                required,
                distinct,
                rule,
                ..
            } => {
                let step = self.count(input, *required, *distinct, *rule, proof.get(at));
                self.done(at + 1, step).into_iter().collect()
            }
        }
    }

    fn leaf(
        &mut self,
        view: &ViewNode,
        variables: &[String],
        atoms: usize,
        join: u32,
        project: u32,
        step: Option<&Step>,
    ) -> Option<u32> {
        let found = step?.body()?;
        let derivations = found.derivations();
        if derivations.len() != atoms || !found.terms().iter().map(|(name, _)| name).eq(variables) {
            return None;
        }
        let inputs = derivations
            .iter()
            .map(|t| self.visible(view, t))
            .collect::<Option<_>>()?;
        let whole = self.apply(join, inputs)?;
        self.apply(project, vec![whole])
    }

    fn count(
        &mut self,
        input: &RowNode,
        required: usize,
        distinct: usize,
        rule: u32,
        step: Option<&Step>,
    ) -> Option<u32> {
        let Step::Group(group) = step? else {
            return None;
        };
        let mut inputs = Vec::new();
        let mut values = Vec::new();
        for (value, proofs) in &group.groups {
            if values.len() == required {
                break;
            }
            let value = self.id(value)?;
            let found = proofs.iter().find_map(|p| {
                self.rows(input, p, 0)
                    .into_iter()
                    .find(|(end, row, _)| *end == p.len() && row[distinct] == value)
            })?;
            inputs.push(found.2);
            values.push(value);
        }
        for (i, &a) in values.iter().enumerate() {
            for &b in &values[i + 1..] {
                inputs.push(self.push(
                    Instruction::Distinct([a, b]),
                    (super::lower::DISTINCT, vec![a, b]),
                ));
            }
        }
        self.apply(rule, inputs)
    }
}

fn instance(head: &Atom, env: &BTreeMap<u16, u32>) -> Option<Vec<u32>> {
    head.terms
        .iter()
        .map(|t| match t {
            Term::Constant(c) => Some(*c),
            Term::Slot(i) => env.get(i).copied(),
        })
        .collect()
}
