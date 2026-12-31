//! Automatic scheduling of the strict value fragment. Workers evaluate the
//! original linked bodies. No session, capability or mutable state is shared.
pub mod dense;
mod device;
mod plan;
mod rdf;
pub mod remote;
mod wire;

use super::{Cached, Engine, encode, vm};
use super::execution::{self, Execution, Kind, Phase, Work, WorkUnit};
use ebo_modules::{KindOfBinding, Program};
use serde::Serialize;
use serde_json::Value as Json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Instant,
};
use wire::Wire;

pub const SOURCE_LIMIT: usize = 64 << 10;
pub const MAX_WORKERS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Cpu,
    Auto,
    Metal,
}

#[derive(Serialize)]
pub struct Task {
    pub name: String,
    pub site: String,
    pub reads: Vec<String>,
    pub placement: &'static str,
}

#[derive(Serialize)]
pub struct Event {
    pub name: String,
    pub worker: usize,
    pub backend: &'static str,
    pub note: Option<String>,
    pub start_ns: u128,
    pub end_ns: u128,
}

#[derive(Serialize)]
pub struct Run<'a> {
    pub plan: &'a [Task],
    pub trace: Vec<Event>,
    pub value: Json,
    pub sequential_match: bool,
}

pub struct Plan {
    program: Program,
    tasks: Vec<Task>,
}

struct Job<'a> {
    index: usize,
    task: &'a Task,
    inputs: Vec<Arc<Wire>>,
    observation: Option<execution::Task>,
}

fn evaluate(
    p: &Program,
    job: Job<'_>,
    policy: Policy,
    journal: Option<&Execution>,
) -> Result<(Wire, device::Receipt), String> {
    let mut deny = |_: &str, _: &str| Err("parallel evaluation cannot read resources".into());
    let mut engine = Engine::new(p, &mut deny);
    engine.strict = true;
    let locals = &p.module(0).locals;
    for (name, input) in job.task.reads.iter().zip(job.inputs) {
        engine.cache.insert(
            (0, locals[name]),
            Cached {
                value: input.value()?,
                evidence: Default::default(),
            },
        );
    }
    let (kernel, receipt) = device::kernel(policy);
    if job.task.placement == "contract" && policy != Policy::Cpu {
        let mut vm = vm::Vm::default();
        vm.kernel = Some(kernel);
        engine.vm = Some(vm);
    }
    let id = locals[&job.task.name];
    let value = match journal {
        Some(log) => engine.observe_execution(log, |engine| engine.force(0, id)),
        None => engine.force(0, id),
    }
    .map_err(|e| e.to_string())?;
    // A missing edge must never be silently repaired by demand evaluation.
    for &(_, dep) in engine.cache.keys() {
        let b = p.binding(dep);
        if b.kind == KindOfBinding::Value
            && id != dep
            && !job.task.reads.iter().any(|s| s == b.key())
        {
            return Err(format!("unplanned read of {}", b.key()));
        }
    }
    let receipt = receipt.borrow().clone();
    if job.task.placement == "contract" && policy == Policy::Metal && receipt.backend != "metal" {
        return Err("required contraction did not execute on Metal".into());
    }
    Ok((Wire::pack(value)?, receipt))
}

type Hook<'a> = &'a (dyn Fn(&str) + Sync);
type Completed = Result<(Event, Wire, Option<execution::Task>), String>;

/// Scheduling is work-conserving. Workers hold separate links of the same
/// frozen bytes because syntax cursors and evaluator caches are thread-local.
fn execute(
    tasks: &[Task],
    location: &str,
    text: &str,
    workers: usize,
    policy: Policy,
    before: Hook<'_>,
    mut observations: BTreeMap<&str, execution::Task>,
    placement: Option<&dyn remote::Placement>,
) -> Result<(Vec<Event>, Json), String> {
    let epoch = Instant::now();
    let (tx, rx) = mpsc::channel::<Job<'_>>();
    let rx = Mutex::new(rx);
    thread::scope(|scope| {
        // Disconnect blocked workers on every exit, even if a later spawn fails.
        let jobs = tx;
        let (done, finished) = mpsc::channel::<Completed>();
        for worker in 0..workers {
            let done = done.clone();
            let queue = &rx;
            thread::Builder::new()
                .name(format!("ebo-parallel-{worker}"))
                .stack_size(8 << 20)
                .spawn_scoped(scope, move || {
                    let owner = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || -> Result<(), String> {
                            let p = plan::link(location, text)?;
                            loop {
                                let next = queue.lock().unwrap().recv();
                                let Ok(mut job) = next else { return Ok(()) };
                                let mut observation = job.observation.take();
                                if let Some(task) = observation.as_mut() {
                                    task.start(Some(worker));
                                }
                                let name = job.task.name.clone();
                                let start_ns = epoch.elapsed().as_nanos();
                                before(&name);
                                let result = match placement {
                                    Some(remote) => remote::checked_job(&p, job, worker, remote),
                                    None => evaluate(&p, job, policy, None),
                                };
                                let (result, receipt) = match result {
                                    Ok(pair) => pair,
                                    Err(error) => {
                                        if let Some(task) = observation {
                                            let cancelled =
                                                placement.is_some_and(|p| p.cancelled());
                                            let phase = if cancelled {
                                                Phase::Cancelled
                                            } else {
                                                Phase::Failed
                                            };
                                            task.end(phase);
                                        }
                                        return Err(error);
                                    }
                                };
                                let event = Event {
                                    name,
                                    worker,
                                    backend: receipt.backend,
                                    note: receipt.note,
                                    start_ns,
                                    end_ns: epoch.elapsed().as_nanos(),
                                };
                                if let Some(task) = observation.as_mut() {
                                    task.awaiting_acceptance();
                                }
                                if done.send(Ok((event, result, observation))).is_err() {
                                    return Ok(());
                                }
                            }
                        },
                    ));
                    if let Err(error) =
                        owner.unwrap_or_else(|_| Err("parallel worker panicked".into()))
                    {
                        let _ = done.send(Err(error));
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        drop(done);
        let mut submitted = BTreeSet::new();
        let mut values = BTreeMap::<String, Arc<Wire>>::new();
        let mut trace = BTreeMap::new();
        while values.len() < tasks.len() {
            for (index, task) in tasks.iter().enumerate() {
                if placement.is_some_and(|p| p.cancelled()) {
                    return Err("remote execution cancelled".into());
                }
                if submitted.len() - values.len() >= workers {
                    break;
                }
                if submitted.contains(&task.name)
                    || !task.reads.iter().all(|dep| values.contains_key(dep))
                {
                    continue;
                }
                let inputs = task.reads.iter().map(|dep| values[dep].clone()).collect();
                submitted.insert(&task.name);
                let mut observation = observations.remove(task.name.as_str());
                if let Some(span) = observation.as_mut() {
                    span.queue();
                }
                jobs.send(Job {
                    index: index + 1,
                    task,
                    inputs,
                    observation,
                })
                .map_err(|e| e.to_string())?;
            }
            if submitted.len() == values.len() {
                return Err("no ready definitions".into());
            }
            let (event, value, observation) = finished.recv().map_err(|e| e.to_string())??;
            if let Some(task) = observation {
                task.finish(
                    Phase::Completed,
                    Some(event.backend),
                    Work::Exact {
                        unit: WorkUnit::ScheduledTasks,
                        accepted: values.len() + 1,
                        total: tasks.len(),
                    },
                );
            }
            values.insert(event.name.clone(), Arc::new(value));
            trace.insert(event.name.clone(), event);
        }
        let events = tasks
            .iter()
            .map(|t| trace.remove(&t.name).unwrap())
            .collect();
        let result = &values[&tasks.last().unwrap().name];
        let Wire::Portable(value) = result.as_ref() else {
            return Err("observe matrix values or rowSums instead of a raw matrix".into());
        };
        Ok((events, value.clone()))
    })
}

impl Plan {
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn run(&self, workers: usize, policy: Policy) -> Result<Run<'_>, String> {
        self.checked(workers, policy, &|_| {}, None)
    }

    /// Run the existing plan and its independent sequential verification.
    pub fn run_observed(
        &self,
        workers: usize,
        policy: Policy,
        journal: &Execution,
    ) -> Result<Run<'_>, String> {
        self.checked(workers, policy, &|_| {}, Some(journal))
    }

    fn checked(
        &self,
        workers: usize,
        policy: Policy,
        before: Hook<'_>,
        journal: Option<&Execution>,
    ) -> Result<Run<'_>, String> {
        self.placed(workers, policy, before, journal, None)
    }

    fn placed(
        &self,
        workers: usize,
        policy: Policy,
        before: Hook<'_>,
        journal: Option<&Execution>,
        placement: Option<&dyn remote::Placement>,
    ) -> Result<Run<'_>, String> {
        let mut root = journal
            .and_then(|journal| journal.task(Kind::Parallel, None, None, vec![], Work::Unknown));
        if let Some(root) = root.as_mut() {
            root.start(None);
        }
        let parent = root.as_ref().map(execution::Task::id);
        let result = self.run_plan(workers, policy, before, journal.zip(parent), placement);
        if let Some(root) = root {
            let phase = if placement.is_some_and(|p| p.cancelled()) {
                Phase::Cancelled
            } else {
                execution::outcome(&result)
            };
            root.finish(phase, None, Work::Unknown);
        }
        result
    }

    fn run_plan(
        &self,
        workers: usize,
        policy: Policy,
        before: Hook<'_>,
        observation: Option<(&Execution, usize)>,
        placement: Option<&dyn remote::Placement>,
    ) -> Result<Run<'_>, String> {
        if !(1..=MAX_WORKERS).contains(&workers) {
            return Err("expected 1..8 workers".into());
        }
        if policy == Policy::Metal && !self.tasks.iter().any(|t| t.placement == "contract") {
            return Err("Metal required but no contraction is demanded".into());
        }
        let source = &self.program.module(0).source;
        let mut tasks = BTreeMap::<&str, execution::Task>::new();
        if let Some((journal, parent)) = observation {
            for task in &self.tasks {
                let dependencies = task
                    .reads
                    .iter()
                    .map(|dep| tasks[dep.as_str()].id())
                    .collect();
                let binding = self.program.binding(self.program.module(0).locals[&task.name]);
                let range = binding.statement.text_range();
                let occurrence = execution::Occurrence {
                    module: 0,
                    start: range.start().into(),
                    end: range.end().into(),
                };
                let work = Work::Exact {
                    unit: WorkUnit::ScheduledTasks,
                    accepted: 0,
                    total: self.tasks.len(),
                };
                if let Some(span) =
                    journal.task(Kind::Scheduled, Some(parent), Some(occurrence), dependencies, work)
                {
                    tasks.insert(&task.name, span);
                }
            }
        }
        let parallel = execute(
            &self.tasks,
            &source.location,
            source.text(),
            workers.min(self.tasks.len()),
            policy,
            before,
            tasks,
            placement,
        );
        if placement.is_some_and(|p| p.cancelled()) {
            return Err("remote execution cancelled".into());
        }
        // Independent evaluation starts with an empty cache. Its diagnostic
        // wins over any competing worker failures regardless of finish order.
        let mut deny = |_: &str, _: &str| Err("reference cannot read resources".into());
        let mut engine = Engine::new(&self.program, &mut deny);
        let target = &self.tasks.last().unwrap().name;
        let mut verification = observation.and_then(|(journal, parent)| {
            journal.task(Kind::Reference, Some(parent), None, vec![], Work::Unknown)
        });
        if let Some(task) = verification.as_mut() {
            task.start(None);
        }
        let reference = engine.run_checked(Some(target));
        if let Some(task) = verification {
            task.finish_evaluation(&reference);
        }
        let mut reference = reference.map_err(|e| e.to_string())?;
        let (trace, value) = parallel?;
        if value != encode(reference.values.remove(0).1)? {
            return Err("parallel result disagrees with sequential reference".into());
        }
        Ok(Run {
            plan: &self.tasks,
            trace,
            value,
            sequential_match: true,
        })
    }
}

#[cfg(test)]
mod tests;
