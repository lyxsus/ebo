//! Automatic scheduling of the strict value fragment. Workers evaluate the
//! original linked bodies. No session, capability or mutable state is shared.
pub mod dense;
mod device;
mod plan;
mod rdf;
mod wire;

use super::{Cached, Engine, encode, vm};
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
    task: &'a Task,
    inputs: Vec<Arc<Wire>>,
}

fn evaluate(p: &Program, job: Job<'_>, policy: Policy) -> Result<(Wire, device::Receipt), String> {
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
    let value = engine.force(0, id).map_err(|e| e.to_string())?;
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
type Completed = Result<(Event, Wire), String>;

/// Scheduling is work-conserving. Workers hold separate links of the same
/// frozen bytes because syntax cursors and evaluator caches are thread-local.
fn execute(
    tasks: &[Task],
    location: &str,
    text: &str,
    workers: usize,
    policy: Policy,
    before: Hook<'_>,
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
                                let Ok(job) = next else { return Ok(()) };
                                let name = job.task.name.clone();
                                let start_ns = epoch.elapsed().as_nanos();
                                before(&name);
                                let (result, receipt) = evaluate(&p, job, policy)?;
                                let event = Event {
                                    name,
                                    worker,
                                    backend: receipt.backend,
                                    note: receipt.note,
                                    start_ns,
                                    end_ns: epoch.elapsed().as_nanos(),
                                };
                                if done.send(Ok((event, result))).is_err() {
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
            for task in tasks {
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
                jobs.send(Job { task, inputs }).map_err(|e| e.to_string())?;
            }
            if submitted.len() == values.len() {
                return Err("no ready definitions".into());
            }
            let (event, value) = finished.recv().map_err(|e| e.to_string())??;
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
        self.checked(workers, policy, &|_| {})
    }

    fn checked(&self, workers: usize, policy: Policy, before: Hook<'_>) -> Result<Run<'_>, String> {
        if !(1..=MAX_WORKERS).contains(&workers) {
            return Err("expected 1..8 workers".into());
        }
        if policy == Policy::Metal && !self.tasks.iter().any(|t| t.placement == "contract") {
            return Err("Metal required but no contraction is demanded".into());
        }
        let source = &self.program.module(0).source;
        let parallel = execute(
            &self.tasks,
            &source.location,
            source.text(),
            workers.min(self.tasks.len()),
            policy,
            before,
        );
        // Independent evaluation starts with an empty cache. Its diagnostic
        // wins over any competing worker failures regardless of finish order.
        let mut deny = |_: &str, _: &str| Err("reference cannot read resources".into());
        let mut engine = Engine::new(&self.program, &mut deny);
        let target = &self.tasks.last().unwrap().name;
        let mut reference = engine
            .run_checked(Some(target))
            .map_err(|e| e.to_string())?;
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
