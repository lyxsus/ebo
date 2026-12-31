//! A placement boundary for the existing work-conserving scheduler.
//!
//! The host installs the same source and entry point at both ends. A job
//! carries only a stable one-based index and the *declared* inputs, in plan
//! order. No source resolver, graph reader, device or host callback crosses it.
use super::{Job, Plan, Policy, Run, Wire, evaluate, plan};
use crate::program::{decode, encode, execution::Execution, offline_call, offline_call_observed};
use serde_json::Value as Json;
use std::sync::Arc;

pub const MAX_VALUES: usize = 256;
pub const MAX_BYTES: usize = 1 << 20;

/// The transported domain is the strict round-trip subset of Ebo JSON.
pub fn validate_values(values: &[Json]) -> Result<(), String> {
    if values.len() > MAX_VALUES {
        return Err("too many remote inputs".into());
    }
    let mut size = 0;
    for value in values {
        size += serde_json::to_vec(value).map_err(|e| e.to_string())?.len();
        if size > MAX_BYTES {
            return Err("remote transfer exceeds 1 MiB".into());
        }
        decode(value.clone())?;
    }
    Ok(())
}

fn portable(value: &Wire) -> Result<&Json, String> {
    match value {
        Wire::Portable(value) => Ok(value),
        _ => Err("placement requires portable JSON values".into()),
    }
}

/// The coordinator supplies lane and task numbers. Neither is a permission.
/// A placement must authenticate both ends and bind responses to the active
/// attempt. The scheduler verifies the value before calling verified().
pub trait Placement: Sync {
    fn dispatch(&self, lane: usize, task: usize, inputs: &[Json]) -> Result<Json, String>;

    fn verified(&self, _task: usize, _value: &Json) -> Result<(), String> {
        Ok(())
    }

    fn cancelled(&self) -> bool {
        false
    }
}

impl Plan {
    /// Run a strict plan with remote CPU placement and independent checking.
    /// Every intermediate value is checked locally before a dependent can
    /// consume it. The whole-program sequential check still runs at the end.
    pub fn run_remote(
        &self,
        workers: usize,
        placement: &dyn Placement,
        journal: Option<&Execution>,
    ) -> Result<Run<'_>, String> {
        self.placed(workers, Policy::Cpu, &|_| {}, journal, Some(placement))
    }

    /// Worker half. The local, pinned plan fixes both the binding and its
    /// ordered input list. Unplanned reads and nonportable results fail.
    pub fn evaluate_remote(
        &self,
        index: usize,
        inputs: Vec<Json>,
        journal: Option<&Execution>,
    ) -> Result<Json, String> {
        let task = index
            .checked_sub(1)
            .and_then(|i| self.tasks.get(i))
            .ok_or("invalid remote task index")?;
        if task.reads.len() != inputs.len() {
            return Err("remote dependency count mismatch".into());
        }
        validate_values(&inputs)?;
        let job = Job {
            index,
            task,
            inputs: inputs
                .into_iter()
                .map(|v| Arc::new(Wire::Portable(v)))
                .collect(),
            observation: None,
        };
        let (wire, _) = evaluate(&self.program, job, Policy::Cpu, journal)?;
        let value = portable(&wire)?;
        validate_values(std::slice::from_ref(value))?;
        Ok(value.clone())
    }
}

/// Execute a host-selected function with the same lazy evaluator used by
/// offline_call. The worker's trusted configuration fixes source and target.
/// Loading imports and host resources is intentionally unavailable.
pub fn call(
    text: &str,
    target: &str,
    inputs: Vec<Json>,
    journal: Option<&Execution>,
) -> Result<Json, String> {
    let program = link_function(text)?;
    call_linked(&program, target, inputs, journal)
}

/// Link only host-installed source. No resolver is installed.
pub fn link_function(text: &str) -> Result<ebo_modules::Program, String> {
    if text.len() > super::SOURCE_LIMIT {
        return Err("remote source exceeds 64 KiB".into());
    }
    plan::link("pinned.ebo", text)
}

pub fn call_linked(
    program: &ebo_modules::Program,
    target: &str,
    inputs: Vec<Json>,
    journal: Option<&Execution>,
) -> Result<Json, String> {
    validate_values(&inputs)?;
    let args = inputs.into_iter().map(decode).collect::<Result<_, _>>()?;
    let value = match journal {
        Some(log) => offline_call_observed(program, target, args, log),
        None => offline_call(program, target, args),
    }
    .map_err(|e| e.to_string())?;
    let result = encode(value)?;
    validate_values(std::slice::from_ref(&result))?;
    Ok(result)
}

pub(super) fn checked_job(
    p: &ebo_modules::Program,
    job: Job<'_>,
    worker: usize,
    remote: &dyn Placement,
) -> Result<(Wire, super::device::Receipt), String> {
    let index = job.index;
    let inputs = job
        .inputs
        .iter()
        .map(|value| portable(value).cloned())
        .collect::<Result<Vec<_>, _>>()?;
    validate_values(&inputs)?;
    let candidate = remote.dispatch(worker, index, &inputs)?;
    validate_values(std::slice::from_ref(&candidate))?;
    if remote.cancelled() {
        return Err("remote execution cancelled".into());
    }
    // Verify each result, including values later hidden by the final answer.
    let (reference, _) = evaluate(p, job, Policy::Cpu, None)?;
    if portable(&reference)? != &candidate {
        return Err("remote binding disagrees with checked execution".into());
    }
    remote.verified(index, &candidate)?;
    Ok((
        Wire::Portable(candidate),
        super::device::Receipt {
            backend: "remote_cpu",
            note: None,
        },
    ))
}

#[cfg(test)]
mod tests;
