//! Solve residual overloads by joining the constructor relations supplied
//! by Ebo. An operation can mention only a known type, an input variable or
//! an earlier result. Cyclic definitions cannot create their own evidence.
use super::super::semantic::contracts::{self, Infix};
use super::{BTreeMap, Id, Kind, Result, Signature, Types};
use std::collections::BTreeSet;

pub(super) fn symbol(op: Kind) -> Option<&'static str> {
    match op {
        Kind::Plus => Some("+"),
        Kind::Minus => Some("-"),
        Kind::Star => Some("*"),
        Kind::Slash => Some("/"),
        Kind::Caret => Some("^"),
        _ => None,
    }
}

struct Equation {
    rule: &'static str,
    inputs: [Id; 2],
    output: Id,
    rows: &'static [Infix],
}

// Accumulate support only for rows participating in a complete assignment.
// In particular, two uses of x and two uses of x*x must agree.
struct Search<'a> {
    types: &'a Types,
    equations: &'a [Equation],
    values: BTreeMap<Id, &'static str>,
    support: Vec<BTreeSet<usize>>,
    remaining: usize,
}

impl Search<'_> {
    fn solve(&mut self, index: usize) -> Result<bool> {
        let Some(eq) = self.equations.get(index) else {
            return Ok(true);
        };
        let mut found = false;
        for (pos, row) in eq.rows.iter().enumerate() {
            self.remaining = self
                .remaining
                .checked_sub(1)
                .ok_or("operator inference budget exceeded")?;
            let mut fresh = [None; 3];
            let mut viable = true;
            for (i, (id, kind)) in [
                (eq.inputs[0], row.left.as_str()),
                (eq.inputs[1], row.right.as_str()),
                (eq.output, row.result.as_str()),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(actual) = self.values.get(&id) {
                    viable = *actual == kind;
                } else if let Some((actual, _)) = &self.types.nodes[id] {
                    viable = actual == kind;
                } else if self
                    .types
                    .domains
                    .bounds
                    .get(&id)
                    .is_some_and(|b| !b.allowed.contains(kind))
                {
                    viable = false;
                } else {
                    fresh[i] = Some(id);
                    self.values.insert(id, kind);
                }
                if !viable {
                    break;
                }
            }
            if viable && self.solve(index + 1)? {
                self.support[index].insert(pos);
                found = true;
            }
            for id in fresh.into_iter().flatten() {
                self.values.remove(&id);
            }
        }
        Ok(found)
    }
}

impl Types {
    fn formal_variables(&self, id: Id) -> BTreeSet<Id> {
        let mut todo = self
            .lexical_inputs
            .iter()
            .map(|(_, t)| *t)
            .collect::<Vec<_>>();
        let mut stage = self.root(id);
        while let Some((name, parts)) = &self.nodes[stage]
            && name == "fn"
            && let Some((result, params)) = parts.split_last()
        {
            todo.extend(params);
            stage = self.root(*result);
        }
        let mut seen = BTreeSet::new();
        while let Some(ty) = todo.pop() {
            let ty = self.root(ty);
            if seen.insert(ty)
                && let Some((_, args)) = &self.nodes[ty]
            {
                todo.extend(args);
            }
        }
        seen.retain(|v| {
            self.nodes[*v].is_none() && !self.lacks.contains_key(v) && !self.dtype_vars.contains(v)
        });
        seen
    }

    pub(super) fn solve_overloads(&mut self, id: Id) -> Result<()> {
        if self.arithmetic.is_empty() {
            return Ok(());
        }
        if self.plan.is_none() || self.arithmetic.len() > 64 {
            return Err("unresolved arithmetic operands".into());
        }
        let mut known = self.formal_variables(id);
        let mut equations = Vec::new();
        for (op, l, r, out) in std::mem::take(&mut self.arithmetic) {
            let (rule, rows) = symbol(op)
                .and_then(contracts::overload)
                .ok_or("unresolved operator")?;
            let inputs = [self.root(l), self.root(r)];
            let output = self.root(out);
            if inputs
                .iter()
                .any(|v| self.nodes[*v].is_none() && !known.contains(v))
                || self.nodes[output].is_some()
                || !known.insert(output)
            {
                return Err("unresolved arithmetic operands".into());
            }
            equations.push(Equation {
                rule,
                inputs,
                output,
                rows,
            });
        }
        let mut search = Search {
            types: self,
            equations: &equations,
            values: BTreeMap::new(),
            support: vec![BTreeSet::new(); equations.len()],
            remaining: 65536,
        };
        if !search.solve(0)? {
            return Err("no compatible operator cases".into());
        }
        let support = search.support;
        for (eq, valid) in equations.into_iter().zip(support) {
            self.contracts.insert(eq.rule.into());
            let cases = valid.into_iter().map(|i| &eq.rows[i]).collect::<Vec<_>>();
            for (pos, id) in eq.inputs.into_iter().enumerate() {
                if self.nodes[id].is_none() {
                    let bound = self.domains.bounds.entry(id).or_default();
                    bound.policies.insert(eq.rule.into());
                    // The exact projection already includes native domain
                    // restrictions as well as the other operator equations.
                    bound.allowed = cases
                        .iter()
                        .map(|row| {
                            if pos == 0 {
                                row.left.clone()
                            } else {
                                row.right.clone()
                            }
                        })
                        .collect();
                }
            }
            if cases.iter().any(|row| row.result == "DenseTensor") {
                self.shapes
                    .residuals
                    .insert("tensor operands require compatible dtypes and dimensions".into());
            }
            self.operators.insert(
                eq.output,
                cases.iter().map(|row| row.key.as_str()).collect(),
            );
            self.nodes[eq.output] = Some((format!("operator:{}", eq.rule), eq.inputs.to_vec()));
        }
        Ok(())
    }
}

impl Signature {
    pub(in crate::static_check) fn operators(&self) -> impl Iterator<Item = Id> + '_ {
        self.types.operators.keys().copied()
    }
    pub(in crate::static_check) fn cases(&self, id: Id) -> impl Iterator<Item = &str> {
        self.types.operators[&id].iter().copied()
    }
}
