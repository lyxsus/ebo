//! Functions that keep their answers. `remember(f)` calls `f` once for each
//! distinct set of arguments.
use super::{Engine, Env, Node, Value, calls::Args, ordered::stable};
use crate::Ground;
use ebo_modules::Result;
use std::{cell::RefCell, collections::BTreeMap};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    One(&'static str, Ground),
    Many(&'static str, Vec<Key>),
}

pub struct Remembered {
    pub function: Value,
    answers: RefCell<BTreeMap<Vec<Key>, Value>>,
}

impl Remembered {
    pub(super) fn new(function: Value) -> Self {
        Self {
            function,
            answers: Default::default(),
        }
    }
}

fn key(v: &Value) -> Option<Key> {
    Some(match v {
        Value::List(xs) | Value::Tuple(xs) => {
            Key::Many(v.kind(), xs.iter().map(key).collect::<Option<_>>()?)
        }
        _ => {
            let k = v.as_ground()?;
            stable(&k).ok()?;
            Key::One(v.kind(), k)
        }
    })
}

impl Engine<'_> {
    pub(super) fn recall(
        &mut self,
        env: &Env,
        node: &Node,
        memo: &Remembered,
        args: &Args,
        ready: Option<Vec<Value>>,
    ) -> Result<Value> {
        // Inside a derivative the function also builds the trace, so it runs.
        if self.tape.is_some() || self.differentiating || self.fold_trace.is_some() {
            return self.invoke(env, node, memo.function.clone(), args, ready);
        }
        let values = match ready {
            Some(values) => values,
            None if !args.named.is_empty() => {
                return Err(self.error(
                    env,
                    node,
                    "P001",
                    "call a remembered function with positional arguments",
                ));
            }
            None => args
                .positional
                .iter()
                .map(|n| self.eval(env, n))
                .collect::<Result<_>>()?,
        };
        let Some(keys) = values.iter().map(key).collect::<Option<Vec<_>>>() else {
            return Err(self.error(
                env,
                node,
                "P001",
                "a remembered function takes exact numbers, text, booleans, names, and lists or tuples of them",
            ));
        };
        if let Some(answer) = memo.answers.borrow().get(&keys) {
            return Ok(answer.clone());
        }
        let answer = self.invoke(env, node, memo.function.clone(), args, Some(values))?;
        // An answer that holds a function may need variables that are freed
        // when their block finishes. Compute such an answer again.
        let mut found = Vec::new();
        if answer.reach(&mut found).is_some() && found.is_empty() {
            memo.answers.borrow_mut().insert(keys, answer.clone());
        }
        Ok(answer)
    }
}
