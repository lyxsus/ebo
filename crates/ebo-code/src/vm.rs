//! Execution is a separate, explicit operation following verification.
use crate::{Instruction, MAX_BITS, Op, Result, Verified};
use num_bigint::BigInt;
use serde_json::{Value as Json, json};
use std::collections::VecDeque;

/// Keep source-order register IDs, including references to later bindings.
/// The checker calls this only after validating all operand indices.
pub(super) fn schedule(code: &[Instruction]) -> Result<Vec<usize>> {
    let mut users = vec![vec![]; code.len()];
    let mut pending = vec![];
    let mut ready = VecDeque::new();
    for (i, inst) in code.iter().enumerate() {
        let args = inst.op.operands();
        for &j in args {
            users.get_mut(j as usize).ok_or("invalid register")?.push(i);
        }
        pending.push(args.len());
        if args.is_empty() {
            ready.push_back(i);
        }
    }
    let mut order = vec![];
    while let Some(i) = ready.pop_front() {
        order.push(i);
        for &j in &users[i] {
            pending[j] -= 1;
            if pending[j] == 0 {
                ready.push_back(j);
            }
        }
    }
    if order.len() != code.len() {
        return Err("cyclic register dependency".into());
    }
    Ok(order)
}

#[derive(Clone, PartialEq, Eq)]
pub enum Scalar {
    Int(BigInt),
    Bool(bool),
}
impl Scalar {
    fn number(&self) -> Result<&BigInt> {
        match self {
            Self::Int(n) => Ok(n),
            Self::Bool(_) => Err("integer operand required".into()),
        }
    }
    fn json(&self) -> Json {
        match self {
            Self::Bool(b) => json!(b),
            Self::Int(x) => match i64::try_from(x) {
                Ok(i) => json!(i),
                Err(_) => json!(x.to_string()),
            },
        }
    }
}
impl Verified {
    /// Compute the final expression. Unused definitions are checked and
    /// scheduled, but demand for the result never forces an unused binding.
    pub fn execute(&self) -> Result<Json> {
        self.evaluate().map(|v| v.json())
    }

    pub fn evaluate(&self) -> Result<Scalar> {
        let code = &self.artifact.instructions;
        let root = self.artifact.result as usize;
        let mut needed = vec![false; code.len()];
        needed[root] = true;
        for &i in self.order.iter().rev() {
            if needed[i] {
                for &j in code[i].op.operands() {
                    needed[j as usize] = true;
                }
            }
        }
        let mut values: Vec<Option<Scalar>> = vec![None; code.len()];
        for &i in &self.order {
            if !needed[i] {
                continue;
            }
            let get = |j: u32| values[j as usize].as_ref().ok_or("uninitialized register");
            let v = match code[i].op {
                Op::LoadInt(n) => Scalar::Int(n.into()),
                Op::LoadBool(b) => Scalar::Bool(b),
                Op::Move(j) => get(j)?.clone(),
                Op::Sum([a, b]) => Scalar::Int(get(a)?.number()? + get(b)?.number()?),
                Op::Product([a, b]) => Scalar::Int(get(a)?.number()? * get(b)?.number()?),
                Op::Equal([a, b]) => Scalar::Bool(get(a)? == get(b)?),
            };
            if let Scalar::Int(n) = &v
                && n.bits() > MAX_BITS
            {
                return Err(format!("integer exceeds {MAX_BITS} bits at register {i}"));
            }
            values[i] = Some(v);
        }
        values[root].take().ok_or_else(|| "missing result".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sort;

    #[test]
    fn detects_cycles_and_handles_repeated_inputs() {
        let inst = |op| Instruction {
            op,
            sort: Sort::Int,
        };
        assert!(schedule(&[inst(Op::Move(1)), inst(Op::Move(0))]).is_err());
        assert!(schedule(&[inst(Op::Move(1))]).is_err());
        assert_eq!(
            schedule(&[inst(Op::Sum([1, 1])), inst(Op::LoadInt(1))]).unwrap(),
            [1, 0]
        );
    }
}
