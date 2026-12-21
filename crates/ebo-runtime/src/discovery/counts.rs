//! Exact summaries for cardinality consumers under assignment edits.
//! A row is the unique multilinear polynomial on assertion indicators.
//! Column j denotes the product of the bits set in j, not a possible world.
use super::{
    Result,
    span::{Row, Span, matrix, reconstruct, strings},
};
use crate::exact::{Number, checked, integer};
use num_traits::{One, Zero};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edits {
    Snapshot,
    Insert,
    Mutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Asserted,
    OwlSameAs,
    Alias,
}

#[derive(Clone, Copy, Debug)]
struct Edit {
    index: usize,
    present: bool,
}

impl Edit {
    fn bit(self) -> usize {
        1 << self.index
    }

    fn apply(self, mask: usize) -> usize {
        if self.present {
            mask | self.bit()
        } else {
            mask & !self.bit()
        }
    }

    // Pull the observation back through an edit on the *assertions*.
    fn pull(self, row: &Row) -> Row {
        let mut out = row.clone();
        for (j, k) in row.iter().enumerate() {
            if j & self.bit() != 0 {
                if self.present {
                    out[j ^ self.bit()] += k;
                }
                out[j] = Number::zero();
            }
        }
        out
    }
}

fn constant(width: usize, value: bool) -> Row {
    let mut row = vec![Number::zero(); width];
    row[0] = integer(u8::from(value));
    row
}

// Dynamic program over equivalence classes and attainable cardinalities.
// If any assertion in the class holds, count all materialized members
// (or just one canonical name). No independent-probability assumption.
fn predicate(n: usize, groups: &BTreeSet<usize>, profile: Profile, accepted: &[bool]) -> Row {
    let mut rows: Vec<Row> = accepted.iter().map(|&b| constant(1 << n, b)).collect();
    for &mask in groups {
        let weight = if profile == Profile::OwlSameAs {
            mask.count_ones() as usize
        } else {
            1
        };
        let mut next = Vec::new();
        for pair in rows.windows(weight + 1) {
            let mut row = pair[0].clone();
            // I(any in group) = 1 - product(1 - x_i)
            let mut monomial = mask;
            while monomial != 0 {
                let sign = if monomial.count_ones() % 2 == 1 {
                    1
                } else {
                    -1
                };
                for j in 0..row.len() {
                    if j & mask == 0 {
                        row[j | monomial] = (&pair[weight][j] - &pair[0][j]) * integer(sign);
                    }
                }
                monomial = (monomial - 1) & mask;
            }
            next.push(row);
        }
        rows = next;
    }
    rows.remove(0)
}

fn evaluate(row: &Row, mask: usize) -> Number {
    row.iter()
        .enumerate()
        .filter(|(j, _)| j & mask == *j)
        .map(|(_, v)| v)
        .sum()
}

fn signature(rows: &[Row], mask: usize) -> Vec<bool> {
    rows.iter()
        .skip(1)
        .map(|r| evaluate(r, mask).is_one())
        .collect()
}

// Split only on relevant variables and merge equal residual expressions
// after every split. Keep one reachable assertion mask per output code.
fn representatives(rows: &[Row], n: usize) -> BTreeMap<Vec<bool>, usize> {
    let mut frontier = BTreeMap::from([(rows[1..].to_vec(), 0)]);
    for index in 0..n {
        let mut next = BTreeMap::new();
        for (residual, mask) in frontier {
            for present in [false, true] {
                let op = Edit { index, present };
                let r: Vec<Row> = residual.iter().map(|x| op.pull(x)).collect();
                next.entry(r).or_insert_with(|| op.apply(mask));
            }
        }
        frontier = next;
    }
    frontier
        .into_iter()
        .map(|(r, m)| (r.iter().map(|x| x[0].is_one()).collect(), m))
        .collect()
}

pub struct CountPlan {
    keys: Vec<String>,
    profile: Profile,
    groups: BTreeSet<usize>,
    policy: Edits,
    accepted: Vec<bool>,
    operations: Vec<Edit>,
    limit: usize,
    code: Option<Code>,
    relation: Option<[String; 2]>,
}

struct Code {
    basis: Span,
    words: Vec<Vec<usize>>,
    decoder: Row,
    updates: Vec<Vec<Row>>,
    states: BTreeMap<Vec<bool>, usize>,
    ids: BTreeMap<Vec<bool>, usize>,
    transitions: Vec<Vec<usize>>,
}

impl CountPlan {
    pub fn build(
        keys: Vec<String>,
        profile: Profile,
        aliases: &[(usize, usize)],
        policy: Edits,
        accepted: Vec<bool>,
        limit: usize,
    ) -> Result<Self> {
        let n = keys.len();
        if !(1..=6).contains(&n)
            || keys.iter().collect::<BTreeSet<_>>().len() != n
            || accepted.len() != n + 1
        {
            return Err(
                "expected 1..6 distinct IRIs and one Boolean per possible cardinality".into(),
            );
        }
        if profile == Profile::Asserted && !aliases.is_empty() {
            return Err("asserted profile does not project aliases".into());
        }
        let mut classes: Vec<_> = (0..n).map(|i| 1usize << i).collect();
        for &(a, b) in aliases {
            if a >= n || b >= n {
                return Err("sameAs endpoint outside the assertion domain".into());
            }
            let union = classes[a] | classes[b];
            for group in &mut classes {
                if *group & union != 0 {
                    *group = union;
                }
            }
        }
        let groups = classes.into_iter().collect();
        let goal = predicate(n, &groups, profile, &accepted);
        let mut operations = vec![];
        for index in 0..n {
            if policy != Edits::Snapshot {
                operations.push(Edit {
                    index,
                    present: true,
                });
            }
            if policy == Edits::Mutable {
                operations.push(Edit {
                    index,
                    present: false,
                });
            }
        }

        let code = Self::compile(n, goal, &operations, limit)?;
        let result = Self {
            keys,
            profile,
            groups,
            policy,
            accepted,
            operations,
            limit,
            code,
            relation: None,
        };
        if result.code.is_some() && !result.verify() {
            return Err("summary failed verification".into());
        }
        Ok(result)
    }

    pub(crate) fn bind_relation(&mut self, names: [String; 2]) {
        self.relation = Some(names);
    }

    pub fn relation(&self) -> Option<&[String; 2]> {
        self.relation.as_ref()
    }

    fn compile(n: usize, goal: Row, operations: &[Edit], limit: usize) -> Result<Option<Code>> {
        // A dependent observation never needs descendants. Pullback is
        // linear, so its children follow from those of earlier rows.
        let mut basis = Span::default();
        basis.extend(constant(1 << n, true));
        let mut words = Vec::new();
        if basis.extend(goal.clone()) {
            words.push(vec![]);
        }
        let mut cursor = 0;
        while cursor < words.len() {
            if words.len() > limit {
                return Ok(None);
            }
            for (id, op) in operations.iter().enumerate() {
                if basis.extend(op.pull(&basis.rows[cursor + 1])) {
                    let mut word = vec![id];
                    word.extend_from_slice(&words[cursor]);
                    words.push(word);
                    if words.len() > limit {
                        return Ok(None);
                    }
                }
            }
            cursor += 1;
        }
        let decoder = basis.coordinates(&goal).ok_or("missing observation")?;
        let updates: Vec<Vec<Row>> = operations
            .iter()
            .map(|op| {
                basis
                    .rows
                    .iter()
                    .map(|r| {
                        basis
                            .coordinates(&op.pull(r))
                            .ok_or("not closed under edits")
                    })
                    .collect()
            })
            .collect::<std::result::Result<_, _>>()?;
        let states = representatives(&basis.rows, n);
        let ids: BTreeMap<_, _> = states
            .keys()
            .cloned()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect();
        let transitions = states
            .values()
            .map(|&m| {
                operations
                    .iter()
                    .map(|op| ids[&signature(&basis.rows, op.apply(m))])
                    .collect()
            })
            .collect();
        Ok(Some(Code {
            basis,
            words,
            decoder,
            updates,
            states,
            ids,
            transitions,
        }))
    }

    pub(crate) fn raw(&self, mask: usize) -> bool {
        let count = self
            .groups
            .iter()
            .filter(|&&g| g & mask != 0)
            .map(|g| {
                if self.profile == Profile::OwlSameAs {
                    g.count_ones() as usize
                } else {
                    1
                }
            })
            .sum::<usize>();
        self.accepted[count]
    }

    /// Reconstruct all basis origins and all future transitions. Linear
    /// independence is checked on the exposed pivot minor a second time.
    pub fn verify(&self) -> bool {
        let Some(code) = &self.code else {
            return false;
        };
        let rows = &code.basis.rows;
        let goal = predicate(self.keys.len(), &self.groups, self.profile, &self.accepted);
        let minor = code.basis.minor();
        let mut test = Span::default();
        if code.ids.len() != code.states.len()
            || code.states != representatives(rows, self.keys.len())
            || code.updates.len() != self.operations.len()
            || code.transitions.len() != code.states.len()
            || code
                .transitions
                .iter()
                .any(|r| r.len() != self.operations.len())
            || code
                .words
                .iter()
                .flatten()
                .any(|&id| id >= self.operations.len())
            || rows.len() != code.words.len() + 1
            || rows[0] != constant(1 << self.keys.len(), true)
            || !rows
                .iter()
                .all(|r| test.extend(minor.iter().map(|&i| r[i].clone()).collect()))
            || !reconstruct(&code.decoder, rows, &goal)
        {
            return false;
        }
        for (word, row) in code.words.iter().zip(&rows[1..]) {
            let r = word
                .iter()
                .rev()
                .fold(goal.clone(), |r, &id| self.operations[id].pull(&r));
            if r != *row {
                return false;
            }
        }
        for (op, update) in self.operations.iter().zip(&code.updates) {
            if update.len() != rows.len()
                || !update
                    .iter()
                    .zip(rows)
                    .all(|(w, r)| reconstruct(w, rows, &op.pull(r)))
            {
                return false;
            }
        }
        code.states.iter().enumerate().all(|(i, (bits, &m))| {
            code.ids.get(bits) == Some(&i)
                && signature(rows, m) == *bits
                && self.raw(m) == evaluate(&goal, m).is_one()
                && self.operations.iter().enumerate().all(|(j, op)| {
                    let next = op.apply(m);
                    code.ids.get(&signature(rows, next)) == Some(&code.transitions[i][j])
                        && self.raw(next) == evaluate(&goal, next).is_one()
                })
        })
    }

    fn op_label(&self, id: usize) -> Json {
        let op = self.operations[id];
        json!([
            if op.present { "add" } else { "remove" },
            self.keys[op.index]
        ])
    }

    fn labels(&self, word: &[usize]) -> Vec<Json> {
        word.iter().map(|&id| self.op_label(id)).collect()
    }

    pub(crate) fn domain(&self) -> &[String] {
        &self.keys
    }
    pub(crate) fn edits(&self) -> Edits {
        self.policy
    }
    pub fn key(&self, iri: &str) -> Result<usize> {
        self.keys
            .iter()
            .position(|s| s == iri)
            .ok_or_else(|| format!("outside assertion domain: {iri}"))
    }

    fn state(&self, code: &Code, mask: usize) -> Result<usize> {
        if mask >= 1 << self.keys.len() {
            return Err("mask outside assertion domain".into());
        }
        code.ids
            .get(&signature(&code.basis.rows, mask))
            .copied()
            .ok_or_else(|| "missing state".into())
    }

    pub fn distinguish(&self, a: usize, b: usize) -> Result<Json> {
        let Some(code) = &self.code else {
            return Ok(self.report());
        };
        let ids = [self.state(code, a)?, self.state(code, b)?];
        let Some(i) = code
            .basis
            .rows
            .iter()
            .skip(1)
            .position(|r| evaluate(r, a) != evaluate(r, b))
        else {
            return Ok(json!({"domain":"distinguish","equivalent":true,"states":ids}));
        };
        let word = &code.words[i];
        let out =
            [a, b].map(|x| self.raw(word.iter().fold(x, |m, &id| self.operations[id].apply(m))));
        Ok(
            json!({"domain":"distinguish","equivalent":false,"states":ids,"edits":self.labels(word),"answers":out}),
        )
    }

    fn edit_index(&self, (present, index): (bool, usize)) -> Result<usize> {
        self.operations
            .iter()
            .position(|e| e.present == present && e.index == index)
            .ok_or_else(|| "edit outside declared policy".into())
    }

    /// Encode once, then evolve only the coordinates. A residual instead
    /// transports the assignments themselves through the reference path.
    pub fn expectation(
        &self,
        mixture: &[(usize, Number)],
        edits: &[(bool, usize)],
    ) -> Result<Number> {
        if !(1..=256).contains(&mixture.len()) || edits.len() > 256 {
            return Err("expected 1..256 weights and at most 256 mixture edits".into());
        }
        let check = |x| checked(x).map_err(|e| e.to_string());
        let mut mass = Number::zero();
        for (m, w) in mixture {
            if *m >= 1 << self.keys.len() || w < &Number::zero() {
                return Err("mask outside assertion domain or negative weight".into());
            }
            mass = check(mass + w)?;
        }
        if !mass.is_one() {
            return Err("mixture weights must sum to one".into());
        }
        let Some(code) = &self.code else {
            let mut result = Number::zero();
            for (m, w) in mixture {
                if self.run(*m, edits)? {
                    result = check(result + w)?;
                }
            }
            return Ok(result);
        };
        let mut message = vec![Number::zero(); code.basis.rows.len()];
        for (m, w) in mixture {
            for (r, v) in code.basis.rows.iter().zip(&mut message) {
                if evaluate(r, *m).is_one() {
                    *v = check(&*v + w)?;
                }
            }
        }
        for &edit in edits {
            let update = &code.updates[self.edit_index(edit)?];
            message = update
                .iter()
                .map(|row| check(super::span::dot(row, &message)))
                .collect::<Result<_>>()?;
        }
        check(super::span::dot(&code.decoder, &message))
    }

    pub fn run(&self, initial: usize, edits: &[(bool, usize)]) -> Result<bool> {
        if initial >= 1 << self.keys.len() {
            return Err("mask outside assertion domain".into());
        }
        let Some(code) = &self.code else {
            // With no certificate, retain raw assertions and run the
            // reference cardinality observation after the final edit.
            let mut mask = initial;
            for &e in edits {
                mask = self.operations[self.edit_index(e)?].apply(mask);
            }
            return Ok(self.raw(mask));
        };
        let mut state = self.state(code, initial)?;
        for &e in edits {
            state = code.transitions[state][self.edit_index(e)?];
        }
        let mask = code
            .states
            .values()
            .nth(state)
            .ok_or("missing representative")?;
        Ok(self.raw(*mask))
    }

    /// Cheap enough to render without serializing every transition matrix.
    pub fn summary(&self) -> Json {
        let mut out = if let Some(code) = &self.code {
            let count = code.states.len();
            json!({"domain":"count","status":"verified","authority":"none",
                "realization":"state transitions for runPlan, exact affine updates for expectPlan",
                "fallback":"rebuild the view and evaluate the original count predicate",
                "states":count,"bits":count.ilog2()+u32::from(!count.is_power_of_two()),
                "dimensions":code.words.len()})
        } else {
            let mut r = super::residual("count", self.limit, "linear coordinates");
            r["realization"] = json!("reference only");
            r["fallback"] = json!("keep assertions and apply the original cardinality test");
            r
        };
        out["profile"] = json!(format!("{:?}", self.profile));
        out["policy"] = json!(format!("{:?}", self.policy));
        out["scope"] =
            json!("Boolean cardinality of a single IRI set, fixed aliases, assertion edits");
        out["keys"] = json!(self.keys);
        out["relation"] = json!(self.relation);
        out["budget"] = json!(self.limit);
        out["groups"] = json!(self.groups);
        out["cardinalityAnswers"] = json!(self.accepted);
        out
    }

    pub fn report(&self) -> Json {
        let mut out = self.summary();
        let Some(code) = &self.code else {
            return out;
        };
        let states: Vec<_> = code
            .states
            .iter()
            .map(|(code, &m)| json!({"code":code,"representative":m,"answer":self.raw(m)}))
            .collect();
        out["classes"] = Json::Array(states);
        out["transitions"] = json!(code.transitions);
        out["operations"] = Json::Array(
            (0..self.operations.len())
                .map(|i| self.op_label(i))
                .collect(),
        );
        out["linear"] = json!({
            "domain":"arbitrary normalized mixtures, constant first, square-free assertion monomials by mask",
            "basis":matrix(&code.basis.rows),"minor":code.basis.minor(),"origins":code.words.iter().map(|w|self.labels(w)).collect::<Vec<_>>(),
            "decoder":strings(&code.decoder),"updates":code.updates.iter().map(|u|matrix(u)).collect::<Vec<_>>()});
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_changed_decoder_update_origin_or_deterministic_transition() {
        let make = || {
            CountPlan::build(
                vec!["urn:x".into(), "urn:y".into()],
                Profile::Asserted,
                &[],
                Edits::Mutable,
                vec![true, true, false],
                3,
            )
            .unwrap()
        };
        let mut plan = make();
        plan.code.as_mut().unwrap().decoder[0] += integer(1);
        assert!(!plan.verify());
        let mut plan = make();
        plan.code.as_mut().unwrap().updates[1][1][0] += integer(1);
        assert!(!plan.verify());
        let mut plan = make();
        plan.code.as_mut().unwrap().words[0] = vec![1];
        assert!(!plan.verify());
        let mut plan = make();
        plan.code.as_mut().unwrap().transitions[0][0] = 999;
        assert!(!plan.verify());
    }
}
