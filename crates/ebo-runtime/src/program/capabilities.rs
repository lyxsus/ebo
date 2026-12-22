//! Structural callability is a property of the public interface. An
//! application is an ordinary lexical call, with the same host checks.
use super::{Engine, Env, Value, neural};
use crate::{
    capability::{self, Decision, Status},
    types::{Check, Type},
};
use ebo_modules::{Result, standard::Native};
use ebo_syntax::Node;
use std::rc::Rc;

impl Engine<'_> {
    pub(super) fn call_target(&mut self, env: &Env, node: &Node, target: Value) -> Result<Value> {
        if !matches!(
            target,
            Value::Module(_)
                | Value::Record(_)
                | Value::Projection(..)
                | Value::Namespace(_)
                | Value::Single { .. }
                | Value::Native(Native::Namespace(_))
        ) {
            return Ok(target);
        }
        let f = self.member(env, node, target, "apply").map_err(|mut err| {
            err.notes
                .push("calling a namespace requires an explicit public apply function".into());
            err
        })?;
        if !neural::callable(&f) {
            return Err(self.error(
                env,
                node,
                "T001",
                format!("apply must be a public function, got {}", f.kind()),
            ));
        }
        Ok(f)
    }

    pub(super) fn check_arrow(
        &mut self,
        env: &Env,
        node: &Node,
        value: &Value,
        required: &Type,
        name: &str,
    ) -> Result<()> {
        let target = self.call_target(env, node, value.clone())?;
        let can = match target {
            Value::Function(_, id) => capability::signature(self.program, id, 0, required),
            Value::Partial(p) => capability::signature(self.program, p.binding, p.group, required),
            other => Decision::ask(format!("{name} satisfies {required}")).stop(
                if neural::callable(&other) {
                    Status::Unresolved
                } else {
                    Status::Refuted
                },
                format!(
                    "{} needs a function with an inspectable signature",
                    other.kind()
                ),
            ),
        };
        let reason = can.reason();
        if can.status != Status::Established {
            let mut e = self.error(
                env,
                node,
                if can.status == Status::Refuted {
                    "T001"
                } else {
                    "T002"
                },
                format!("{name}: {reason}"),
            );
            e.notes.extend(can.dependencies);
            return Err(e);
        }
        self.evidence.checks.insert(
            self.next_check,
            Rc::new(Check {
                site: self.site(env, node),
                variable: name.into(),
                value: can.realization.unwrap(),
                expected: required.to_string(),
                status: crate::types::Status::Established,
                reason,
                snapshot: None,
                evidence: None,
            }),
        );
        self.next_check += 1;
        Ok(())
    }
}
