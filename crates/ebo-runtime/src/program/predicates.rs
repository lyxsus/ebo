//! Ordered list predicates. Concrete traversal uses constant extra space.
//! Only unresolved decisions need storage, bounded by the exact kernel's
//! expression depth. No matching items or filtered list are retained.

use super::{Demand, Engine, Env, Value, neural};
use crate::exact::Op;
use ebo_modules::Result;
use ebo_syntax::Node;

#[derive(Clone, Copy)]
pub(super) enum Quantifier {
    Any,
    All,
    One,
}

impl Engine<'_> {
    /// Like map, accept callable values and charge the shared application
    /// budget. Charge only visited items, including nested predicate calls.
    pub(super) fn predicate_traversal(
        &mut self,
        env: &Env,
        node: &Node,
        quantifier: Quantifier,
        predicate: &Value,
        input: &Value,
    ) -> Result<Value> {
        use Quantifier::*;
        if !neural::callable(predicate) {
            return Err(self.error(env, node, "N001", "expected a unary callable"));
        }
        let Value::List(items) = input else {
            return Err(self.error(env, node, "P001", "collection predicate requires a list"));
        };

        let mut guards = Vec::new();
        let mut seen = false;
        let mut prefix_hit = false;
        let mut answer = Value::Bool(matches!(quantifier, All));
        // For one, also track the suffix answer assuming a previous hit.
        let mut no_more = Value::Bool(true);
        for item in items.iter() {
            let left = self.mapping_remaining.get().checked_sub(1).ok_or_else(|| {
                self.error(
                    env,
                    node,
                    "N001",
                    "collection predicate call budget exceeded",
                )
            })?;
            self.mapping_remaining.set(left);
            let apply =
                |engine: &mut Self| match engine.applied(env, node, predicate, item.clone())? {
                    v @ (Value::Bool(_) | Value::Residual(_)) => Ok(v),
                    v => Err(engine.error(
                        env,
                        node,
                        "K001",
                        format!("collection predicate must return Bool, got {}", v.kind()),
                    )),
                };
            // A reached error or session pause propagates unchanged. Once a
            // guard is open, compile the remaining calls like conditional
            // branches. Pure failures stay behind their guards during reduce.
            let result = if guards.is_empty() {
                apply(self)?
            } else {
                let evidence = std::mem::take(&mut self.evidence);
                let demand = std::mem::replace(&mut self.demand, Demand::Trace);
                self.suspended += 1;
                let result = apply(self);
                self.suspended -= 1;
                self.demand = demand;
                self.unresolved(env, node, evidence, result)?
            };
            match (quantifier, result) {
                (Any, Value::Bool(true)) | (All, Value::Bool(false)) => {
                    answer = Value::Bool(matches!(quantifier, Any));
                    break;
                }
                (One, Value::Bool(true)) if seen => {
                    answer = Value::Bool(false);
                    no_more = Value::Bool(false);
                    break;
                }
                (One, Value::Bool(true)) => {
                    seen = true;
                    // Keep the position of the first hit. A preceding open
                    // guard may make this the second and skip a failing tail.
                    if guards.is_empty() {
                        prefix_hit = true;
                    } else {
                        guards.push(Value::Bool(true));
                    }
                }
                (_, Value::Bool(_)) => {}
                (_, guard) => {
                    if guards.len() >= 80 {
                        return Err(self.error(
                            env,
                            node,
                            "K004",
                            "predicate residual exceeds 80 levels",
                        ));
                    }
                    guards.push(guard);
                }
            }
        }

        for guard in guards.into_iter().rev() {
            if matches!(guard, Value::Bool(true)) {
                answer = no_more;
                no_more = Value::Bool(false);
                continue;
            }
            if prefix_hit {
                no_more = self.math_op(env, node, Op::If, &[guard, Value::Bool(false), no_more])?;
                continue;
            }
            let hit = match quantifier {
                Any => Value::Bool(true),
                All => answer.clone(),
                One => no_more.clone(),
            };
            let miss = if matches!(quantifier, All) {
                Value::Bool(false)
            } else {
                answer
            };
            answer = self.math_op(env, node, Op::If, &[guard.clone(), hit, miss])?;
            if matches!(quantifier, One) {
                no_more = self.math_op(env, node, Op::If, &[guard, Value::Bool(false), no_more])?;
            }
        }
        Ok(if prefix_hit { no_more } else { answer })
    }
}
