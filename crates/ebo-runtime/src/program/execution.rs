//! Bounded lifecycle observation. One journal belongs to one execution.
//! Consumers read copies and never hold a lock during I/O or callbacks.
pub mod stream;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

pub const MAX_TASKS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Evaluation,
    Parallel,
    Call,
    Native,
    Binding,
    Scheduled,
    Reference,
    NativeMap,
    Reactive,
    Edit,
    Stage,
    Publication,
    Acknowledgement,
    Distributed,
    ShardRequest,
    ShardWorker,
    Remote,
    Admission,
    Receipt,
    Reconstruction,
    Compilation,
    Verification,
    Transfer,
    Coverage,
    Cancellation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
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
    Running,
    Waiting,
    Cancelled,
    Lost,
    Fallback,
    Residual,
    Published,
    Accepted,
    Replayed,
    Paused,
    CancelRequested,
    Acknowledged,
    Stopped,
    Unconfirmed,
    /// The compact loop replaced the current frame with a tail call.
    Transferred,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkUnit {
    ScheduledTasks,
    MapItems,
    Stages,
    RoundReads,
}

/// Module index and UTF-8 byte offsets in the linked program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Occurrence {
    pub module: usize,
    pub start: u32,
    pub end: u32,
}

/// Coordinates are local to the observed owner. A retry can split a lost
/// command across sites, or combine parts of several lost commands.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub enum Detail {
    Reactive {
        revision: u64,
        attempt: usize,
        stage: Option<usize>,
    },
    Shard {
        round: usize,
        attempt: usize,
        site: usize,
        /// One-based positions in the round, without exposing projection masks.
        reads: Vec<usize>,
        retry_of: Vec<usize>,
        replayed: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    pub sequence: usize,
    pub task: usize,
    pub parent: Option<usize>,
    pub kind: Kind,
    pub phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Box<Detail>>,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunIdentity {
    pub run: [u8; 16],
    pub program: [u8; 32],
    pub input: [u8; 32],
    pub runtime: [u8; 32],
}

struct Shared {
    lowered_calls: bool,
    identity: Option<RunIdentity>,
    epoch: Instant,
    changed: Condvar,
    state: Mutex<State>,
}

// Store immutable metadata once. Only a subscriber needs owned copies of
// source ranges, edges and revision details on each lifecycle transition.
struct Definition {
    kind: Kind,
    parent: Option<usize>,
    occurrence: Option<Occurrence>,
    dependencies: Vec<usize>,
    detail: Option<Box<Detail>>,
}

#[derive(Clone, Copy)]
struct Transition {
    task: usize,
    phase: Phase,
    shared_work: Option<usize>,
    worker: Option<usize>,
    backend: Option<&'static str>,
    error_code: Option<&'static str>,
    work: Work,
}

struct Recorded {
    event: Transition,
    elapsed_ns: u128,
    omitted_tasks: usize,
}

#[derive(Default)]
struct State {
    events: Vec<Recorded>,
    waiting: usize,
    tasks: Vec<Definition>,
    // A parallel plan owns the journal root. Only the scheduler accepts
    // its results. Worker and cleanup transitions must see that same count.
    scheduled_accepted: usize,
    omitted: usize,
    closed: bool,
}

pub struct Batch {
    pub identity: Option<RunIdentity>,
    pub events: Vec<Event>,
    pub closed: bool,
}

#[derive(Serialize)]
pub(super) struct CellSummary {
    phase: Option<Phase>,
    code: Option<&'static str>,
    pub(super) events: usize,
    tasks: usize,
    pub(super) omitted: usize,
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
        Self::create(None, false)
    }

    pub fn pinned(identity: RunIdentity) -> Self {
        Self::create(Some(identity), false)
    }

    /// Also record entered compact bodies and inlined calls. This is an
    /// explicit cost for hosts that need worker-side call trees. Generated
    /// machine instructions are still opaque and are never deoptimized.
    pub fn with_lowered_calls(identity: Option<RunIdentity>) -> Self {
        Self::create(identity, true)
    }

    pub(super) fn lowered_calls(&self) -> bool {
        self.0.lowered_calls
    }

    fn create(identity: Option<RunIdentity>, lowered_calls: bool) -> Self {
        Self(Arc::new(Shared {
            lowered_calls,
            identity,
            epoch: Instant::now(),
            changed: Condvar::new(),
            state: Mutex::new(State {
                events: Vec::with_capacity(6),
                tasks: Vec::with_capacity(2),
                ..State::default()
            }),
        }))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        snapshot.apply(self.read(0, Duration::ZERO).events);
        snapshot
    }

    /// Read a completed cell's root and coverage without expanding every
    /// transition or depending on delivery to an external observer.
    pub(super) fn cell_summary(&self) -> CellSummary {
        let state = self.0.state.lock().unwrap();
        let root = state
            .events
            .last()
            .filter(|r| state.closed && r.event.task == 0);
        CellSummary {
            phase: root.map(|r| r.event.phase),
            code: root.and_then(|r| r.event.error_code),
            events: state.events.len(),
            tasks: state.tasks.len(),
            omitted: state.omitted,
        }
    }

    pub fn read(&self, cursor: usize, timeout: Duration) -> Batch {
        let mut state = self.0.state.lock().unwrap();
        if !state.closed && cursor >= state.events.len() && !timeout.is_zero() {
            // Register under the producer lock so an append cannot race the wait.
            state.waiting += 1;
            state = self
                .0
                .changed
                .wait_timeout_while(state, timeout, |state| {
                    !state.closed && cursor >= state.events.len()
                })
                .unwrap()
                .0;
            state.waiting -= 1;
        }
        Batch {
            identity: self.0.identity,
            events: state
                .events
                .get(cursor..)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(offset, record)| state.expand(cursor + offset + 1, record))
                .collect(),
            closed: state.closed,
        }
    }

    pub(crate) fn task(
        &self,
        kind: Kind,
        parent: Option<usize>,
        occurrence: Option<Occurrence>,
        dependencies: Vec<usize>,
        work: Work,
    ) -> Option<Task> {
        let task = Definition {
            kind,
            parent,
            occurrence,
            dependencies,
            detail: None,
        };
        self.register(task, work, false)
    }

    /// Local work that requires no scheduling or cache lookup can start at
    /// admission. Publish both phases with the same local timestamp before
    /// calling user code. A cursor may still fall between the two events.
    pub(super) fn begin(
        &self,
        kind: Kind,
        parent: Option<usize>,
        occurrence: Option<Occurrence>,
    ) -> Option<Task> {
        let task = Definition {
            kind,
            parent,
            occurrence,
            dependencies: vec![],
            detail: None,
        };
        self.register(task, Work::Unknown, true)
    }

    fn register(&self, task: Definition, work: Work, start: bool) -> Option<Task> {
        let mut state = self.0.state.lock().unwrap();
        let id = state.tasks.len();
        if state.closed || (task.parent.is_none() && id != 0) {
            return None;
        }
        if id == MAX_TASKS {
            state.omitted = state.omitted.saturating_add(1);
            return None;
        }
        state.tasks.push(task);
        let mut event = Transition {
            task: id,
            phase: Phase::Discovered,
            shared_work: None,
            worker: None,
            backend: None,
            error_code: None,
            work,
        };
        let elapsed_ns = self.0.epoch.elapsed().as_nanos();
        if start {
            state.record(event, elapsed_ns);
            event.phase = Phase::Started;
        }
        self.append_at(&mut state, event, elapsed_ns);
        Some(Task {
            execution: self.clone(),
            event,
        })
    }

    fn append(&self, state: &mut State, event: Transition) {
        self.append_at(state, event, self.0.epoch.elapsed().as_nanos());
    }

    fn append_at(&self, state: &mut State, event: Transition, elapsed_ns: u128) {
        state.record(event, elapsed_ns);
        if state.waiting != 0 {
            self.0.changed.notify_all();
        }
    }
}

impl State {
    fn record(&mut self, mut event: Transition, elapsed_ns: u128) {
        // Stamp the immutable copy under the journal lock. A task may have
        // waited in a queue while another worker's result was accepted.
        if let Work::Exact {
            unit: WorkUnit::ScheduledTasks,
            accepted,
            total,
        } = &mut event.work
        {
            if event.phase == Phase::Completed {
                debug_assert_eq!(*accepted, self.scheduled_accepted + 1);
                debug_assert!(*accepted <= *total);
                self.scheduled_accepted = *accepted;
            } else {
                *accepted = self.scheduled_accepted;
            }
        }
        self.events.push(Recorded {
            event,
            elapsed_ns,
            omitted_tasks: self.omitted,
        });
    }

    fn expand(&self, sequence: usize, record: &Recorded) -> Event {
        let current = record.event;
        let task = &self.tasks[current.task];
        Event {
            sequence,
            task: current.task,
            parent: task.parent,
            kind: task.kind,
            phase: current.phase,
            detail: task.detail.clone(),
            occurrence: task.occurrence,
            dependencies: task.dependencies.clone(),
            shared_work: current.shared_work,
            worker: current.worker,
            backend: current.backend,
            error_code: current.error_code,
            elapsed_ns: record.elapsed_ns,
            work: current.work,
            omitted_tasks: record.omitted_tasks,
        }
    }
}

impl Default for Execution {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct Task {
    execution: Execution,
    event: Transition,
}

impl Task {
    pub(crate) fn id(&self) -> usize {
        self.event.task
    }

    pub(crate) fn child(&self, kind: Kind, detail: Detail, work: Work) -> Option<Task> {
        let task = Definition {
            kind,
            parent: Some(self.id()),
            occurrence: None,
            dependencies: vec![],
            detail: Some(Box::new(detail)),
        };
        self.execution.register(task, work, false)
    }

    fn emit(&mut self, phase: Phase) {
        self.event.phase = phase;
        let mut state = self.execution.0.state.lock().unwrap();
        self.execution.append(&mut state, self.event);
    }

    pub(crate) fn wait_for_reply(&mut self) {
        self.emit(Phase::Waiting);
    }

    pub(super) fn journal(&self) -> Execution {
        self.execution.clone()
    }

    pub(super) fn start_backend(&mut self, backend: &'static str) {
        self.event.backend = Some(backend);
        self.start(None);
    }

    /// Retain the last accepted count on errors. Emit at most seven partial
    /// updates per map, regardless of the number of source elements.
    pub(super) fn mapped(&mut self, accepted: usize, total: usize) {
        self.event.work = Work::Exact {
            unit: WorkUnit::MapItems,
            accepted,
            total,
        };
        if accepted > 0 && accepted < total && accepted.is_multiple_of(total.div_ceil(8)) {
            self.emit(Phase::Running);
        }
    }

    pub(super) fn end(mut self, phase: Phase) {
        self.event.phase = phase;
    }

    pub(super) fn queue(&mut self) {
        self.emit(Phase::Queued);
    }

    pub(crate) fn start(&mut self, worker: Option<usize>) {
        self.event.worker = worker;
        self.emit(Phase::Started);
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
        self.end(match result {
            Err(error) if cancelled(error) => Phase::Cancelled,
            _ => outcome(result),
        });
    }

    pub(crate) fn finish(mut self, phase: Phase, backend: Option<&'static str>, work: Work) {
        self.event.phase = phase;
        self.event.backend = backend;
        self.event.work = work;
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        let mut state = self.execution.0.state.lock().unwrap();
        let task = &state.tasks[self.event.task];
        let root = task.parent.is_none();
        self.event.phase = match self.event.phase {
            Phase::Discovered | Phase::Queued => Phase::Skipped,
            Phase::Started
                if matches!(task.kind, Kind::Reactive | Kind::Distributed | Kind::Edit) =>
            {
                Phase::Cancelled
            }
            Phase::Waiting => Phase::Cancelled,
            Phase::Started | Phase::Running => Phase::Failed,
            phase => phase,
        };
        self.execution.append(&mut state, self.event);
        if root {
            state.closed = true;
            // The terminal append already woke readers under this same lock.
        }
    }
}

// M009 also covers time and memory limits. Only the cancellation diagnostic
// emitted at the existing evaluator safe point denotes a cancelled read.
pub(super) fn cancelled(error: &ebo_modules::Problem) -> bool {
    error.code == "M009" && error.message == "read cancelled"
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
    fn queued_work_sees_acceptance_between_queue_and_start() {
        let log = Execution::new();
        let root = log.begin(Kind::Parallel, None, None).unwrap();
        let at = |accepted| Work::Exact {
            unit: WorkUnit::ScheduledTasks,
            accepted,
            total: 2,
        };
        let task = || {
            log.task(Kind::Scheduled, Some(root.id()), None, vec![], at(0))
                .unwrap()
        };
        let mut first = task();
        let mut delayed = task();
        first.queue();
        delayed.queue();
        first.start(Some(0));
        first.finish(Phase::Completed, Some("cpu"), at(1));
        delayed.start(Some(1));
        let id = delayed.id();
        delayed.end(Phase::Cancelled);
        root.end(Phase::Cancelled);
        let events = log.read(0, Duration::ZERO).events;
        let history: Vec<_> = events
            .iter()
            .filter(|event| event.task == id)
            .map(|event| (event.phase, event.work))
            .collect();
        assert_eq!(
            history,
            [
                (Phase::Discovered, at(0)),
                (Phase::Queued, at(0)),
                (Phase::Started, at(1)),
                (Phase::Cancelled, at(1)),
            ]
        );
        assert_eq!(events.last().unwrap().work, Work::Unknown);
    }

    #[test]
    fn immediate_admission_keeps_every_cursor_and_prior_transition() {
        let journal = Execution::new();
        let root = journal.begin(Kind::Evaluation, None, None).unwrap();
        let at = Occurrence {
            module: 7,
            start: 12,
            end: 19,
        };
        let child = journal
            .begin(Kind::Binding, Some(root.id()), Some(at))
            .unwrap();
        let live = journal.read(3, Duration::ZERO);
        assert!(!live.closed);
        assert_eq!(live.events.len(), 1);
        assert_eq!(live.events[0].phase, Phase::Started);
        assert_eq!(live.events[0].sequence, 4);
        assert_eq!(live.events[0].occurrence, Some(at));
        child.end(Phase::Completed);
        root.end(Phase::Completed);
        let all = journal.read(0, Duration::ZERO);
        assert_eq!(all.events.len(), 6);
        assert_eq!(all.events[3], live.events[0]);
        assert_eq!(all.events[2].phase, Phase::Discovered);
        assert_eq!(all.events[2].elapsed_ns, all.events[3].elapsed_ns);
        for cursor in 0..=all.events.len() {
            let batch = journal.read(cursor, Duration::ZERO);
            assert!(batch.closed);
            assert_eq!(batch.events, all.events[cursor..]);
        }
        assert!(journal.read(usize::MAX, Duration::ZERO).events.is_empty());
    }

    #[test]
    fn shared_metadata_keeps_distinct_work_samples_and_independent_reads() {
        let journal = Execution::new();
        let root = journal.begin(Kind::Evaluation, None, None).unwrap();
        let mut map = journal
            .task(
                Kind::NativeMap,
                Some(root.id()),
                None,
                vec![0],
                Work::Unknown,
            )
            .unwrap();
        map.mapped(0, 8);
        map.start(Some(5));
        map.mapped(1, 8);
        map.mapped(2, 8);
        map.end(Phase::Failed);
        root.end(Phase::Failed);
        let mut copy = journal.read(2, Duration::ZERO);
        copy.events[0].dependencies.clear();
        let events = journal.read(2, Duration::ZERO).events;
        assert_eq!(events[0].work, Work::Unknown);
        assert_eq!(events[0].worker, None);
        assert_eq!(events[0].dependencies, [0]);
        for (index, expected) in [0, 1, 2, 2].into_iter().enumerate() {
            let event = &events[index + 1];
            assert_eq!(event.dependencies, [0]);
            assert_eq!(event.worker, Some(5));
            assert_eq!(
                event.work,
                Work::Exact {
                    unit: WorkUnit::MapItems,
                    accepted: expected,
                    total: 8
                }
            );
        }
        assert_eq!(events[4].phase, Phase::Failed);
    }

    #[test]
    fn bounded_journal_retains_terminals_without_a_reader() {
        let journal = Execution::new();
        let mut root = journal
            .task(Kind::Evaluation, None, None, vec![], Work::Unknown)
            .unwrap();
        root.start(None);
        for _ in 0..MAX_TASKS + 9 {
            if let Some(mut child) =
                journal.task(Kind::Call, Some(root.id()), None, vec![], Work::Unknown)
            {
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
