//! Bounded lifecycle observation. One journal belongs to one execution.
//! Consumers read copies and never hold a lock during I/O or callbacks.
use serde::Serialize;
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

pub const MAX_TASKS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Evaluation,
    Parallel,
    Call,
    Native,
    Binding,
    Scheduled,
    Reference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Discovered,
    Queued,
    Started,
    Completed,
    Failed,
    Reused,
    Skipped,
    Abandoned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "certainty", rename_all = "snake_case")]
pub enum Work {
    Unknown,
    /// Reserved for a producer with a calibrated basis. Neither local adapter
    /// estimates work.
    Estimated {
        unit: WorkUnit,
        lower: usize,
        upper: usize,
        basis: &'static str,
    },
    Exact {
        unit: WorkUnit,
        accepted: usize,
        total: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkUnit {
    ScheduledTasks,
}

/// Module index and UTF-8 byte offsets in the linked program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Occurrence {
    pub module: usize,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    pub sequence: usize,
    pub task: usize,
    pub parent: Option<usize>,
    pub kind: Kind,
    pub phase: Phase,
    pub occurrence: Option<Occurrence>,
    pub dependencies: Vec<usize>,
    pub shared_work: Option<usize>,
    pub worker: Option<usize>,
    pub backend: Option<&'static str>,
    pub error_code: Option<&'static str>,
    pub elapsed_ns: u128,
    pub work: Work,
    pub omitted_tasks: usize,
}

/// A cursor counts events already consumed. Retained events can be replayed
/// from zero, and duplicate batches can be ignored by sequence. The entire
/// bounded prefix of task lifecycles is retained, including their terminals.
#[derive(Clone)]
pub struct Execution(Arc<Shared>);

/// Opaque host-assigned identities. Use redacted revision identifiers under
/// the host's permission policy. The journal does not inspect input data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RunIdentity {
    pub run: [u8; 16],
    pub program: [u8; 32],
    pub input: [u8; 32],
    pub runtime: [u8; 32],
}

struct Shared {
    identity: Option<RunIdentity>,
    epoch: Instant,
    changed: Condvar,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
    waiting: usize,
    tasks: usize,
    omitted: usize,
    closed: bool,
}

pub struct Batch {
    pub identity: Option<RunIdentity>,
    pub events: Vec<Event>,
    pub closed: bool,
}

/// Latest state of each admitted task, reconstructed from local journal
/// batches. Per-task sequence checks make duplicates and reordering harmless.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub tasks: BTreeMap<usize, Event>,
    pub sequence: usize,
    pub omitted_tasks: usize,
}

impl Snapshot {
    pub fn apply(&mut self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.sequence = self.sequence.max(event.sequence);
            self.omitted_tasks = self.omitted_tasks.max(event.omitted_tasks);
            let prior = self.tasks.entry(event.task);
            match prior {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(event);
                }
                std::collections::btree_map::Entry::Occupied(mut slot)
                    if slot.get().sequence < event.sequence =>
                {
                    slot.insert(event);
                }
                _ => {}
            }
        }
    }
}

impl Execution {
    /// Create an unpinned journal for local inspection.
    pub fn new() -> Self {
        Self::create(None)
    }

    pub fn pinned(identity: RunIdentity) -> Self {
        Self::create(Some(identity))
    }

    fn create(identity: Option<RunIdentity>) -> Self {
        Self(Arc::new(Shared {
            identity,
            epoch: Instant::now(),
            changed: Condvar::new(),
            state: Mutex::new(State {
                events: Vec::with_capacity(6),
                ..State::default()
            }),
        }))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.apply(self.read(0, Duration::ZERO).events);
        snapshot
    }

    pub fn read(&self, cursor: usize, timeout: Duration) -> Batch {
        let mut state = self.0.state.lock().unwrap();
        if !state.closed && cursor >= state.events.len() && !timeout.is_zero() {
            // Register under the producer lock so an append cannot race the wait.
            state.waiting += 1;
            state = self.0.changed.wait_timeout_while(state, timeout, |state| {
                !state.closed && cursor >= state.events.len()
            }).unwrap().0;
            state.waiting -= 1;
        }
        Batch {
            identity: self.0.identity,
            events: state.events.get(cursor..).unwrap_or_default().to_vec(),
            closed: state.closed,
        }
    }

    pub(super) fn task(
        &self,
        kind: Kind,
        parent: Option<usize>,
        occurrence: Option<Occurrence>,
        dependencies: Vec<usize>,
        work: Work,
    ) -> Option<Task> {
        let mut state = self.0.state.lock().unwrap();
        if state.closed || (parent.is_none() && state.tasks != 0) {
            return None;
        }
        if state.tasks == MAX_TASKS {
            state.omitted = state.omitted.saturating_add(1);
            return None;
        }
        let id = state.tasks;
        state.tasks += 1;
        let event = Event {
            sequence: 0,
            task: id,
            parent,
            kind,
            phase: Phase::Discovered,
            occurrence,
            dependencies,
            shared_work: None,
            worker: None,
            backend: None,
            error_code: None,
            elapsed_ns: 0,
            work,
            omitted_tasks: 0,
        };
        self.append(&mut state, event.clone());
        Some(Task {
            execution: self.clone(),
            event,
        })
    }

    fn append(&self, state: &mut State, mut event: Event) {
        event.sequence = state.events.len() + 1;
        event.elapsed_ns = self.0.epoch.elapsed().as_nanos();
        event.omitted_tasks = state.omitted;
        state.events.push(event);
        if state.waiting != 0 {
            self.0.changed.notify_all();
        }
    }
}

impl Default for Execution {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) struct Task {
    execution: Execution,
    event: Event,
}

impl Task {
    pub(super) fn id(&self) -> usize {
        self.event.task
    }

    pub(super) fn queue(&mut self) {
        self.event.phase = Phase::Queued;
        let mut state = self.execution.0.state.lock().unwrap();
        self.execution.append(&mut state, self.event.clone());
    }

    pub(super) fn start(&mut self, worker: Option<usize>) {
        self.event.phase = Phase::Started;
        self.event.worker = worker;
        let mut state = self.execution.0.state.lock().unwrap();
        self.execution.append(&mut state, self.event.clone());
    }

    pub(super) fn reuse(&mut self, physical: usize) {
        self.event.shared_work = Some(physical);
    }

    /// A worker produced a result whose scheduler has yet to accept it.
    pub(super) fn awaiting_acceptance(&mut self) {
        self.event.phase = Phase::Abandoned;
    }

    pub(super) fn finish_evaluation<T>(mut self, result: &ebo_modules::Result<T>) {
        self.event.error_code = result.as_ref().err().map(|problem| problem.code);
        self.finish(outcome(result), None, Work::Unknown);
    }

    pub(super) fn finish(mut self, phase: Phase, backend: Option<&'static str>, work: Work) {
        self.event.phase = phase;
        self.event.backend = backend;
        self.event.work = work;
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.event.phase = match self.event.phase {
            Phase::Discovered | Phase::Queued => Phase::Skipped,
            Phase::Started => Phase::Failed,
            phase => phase,
        };
        let mut state = self.execution.0.state.lock().unwrap();
        self.execution.append(&mut state, self.event.clone());
        if self.event.parent.is_none() && matches!(self.event.kind, Kind::Parallel | Kind::Evaluation) {
            state.closed = true;
            // The terminal append already woke readers under this same lock.
        }
    }
}

pub(super) fn outcome<T, E>(result: &Result<T, E>) -> Phase {
    if result.is_ok() {
        Phase::Completed
    } else {
        Phase::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_journal_retains_terminals_without_a_reader() {
        let journal = Execution::new();
        let mut root = journal.task(Kind::Evaluation, None, None, vec![], Work::Unknown).unwrap();
        root.start(None);
        for _ in 0..MAX_TASKS + 9 {
            if let Some(mut child) = journal.task(
                Kind::Call, Some(root.id()), None, vec![], Work::Unknown,
            ) {
                child.start(None);
                child.finish(Phase::Completed, None, Work::Unknown);
            }
        }
        root.finish(Phase::Completed, None, Work::Unknown);
        let batch = journal.read(0, Duration::ZERO);
        assert!(batch.closed);
        assert_eq!(batch.events.len(), MAX_TASKS * 3);
        let last = batch.events.last().unwrap();
        assert_eq!(last.phase, Phase::Completed);
        assert_eq!(last.omitted_tasks, 10);
        assert_eq!(journal.snapshot().tasks.len(), MAX_TASKS);
    }
}
