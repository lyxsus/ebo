//! One isolated process for one attempt. The only application data channels
//! are stdin (a bounded request) and stdout (one bounded response). Stderr
//! carries a typed journal. The supervisor ignores all other stderr.
use super::*;
use config::Artifact;
use ebo_runtime::{
    memory::{self, Allowance},
    program::{
        execution::Execution,
        parallel::{Plan, remote},
    },
};
use std::{
    io::{self, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub artifact: Artifact,
    pub assignment: Assignment,
    pub worker: Producer,
}

use super::worker::{MAX_SLOT_FRAMES, SNAPSHOT_BYTES, SNAPSHOT_TASKS};
use std::{collections::BTreeSet, sync::Mutex};

// An evaluator may produce three or more rows per admitted task. After
// the supervisor has explicitly seen overflow and filled its *permanent*
// snapshot slots, writing a new span cannot change either retained set.
// Track their keys only if the byte limit could not have affected admission.
pub(super) struct Cursor {
    sequence: usize,
    keys: Option<BTreeSet<Key>>,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            sequence: 0,
            keys: Some(BTreeSet::new()),
        }
    }
}

impl Cursor {
    pub(super) fn encode(
        &mut self,
        mut frame: Frame,
    ) -> std::result::Result<Option<Vec<u8>>, &'static str> {
        self.sequence += 1;
        frame.sequence = self.sequence;
        if self.sequence > MAX_SLOT_FRAMES + 1
            && let Some(keys) = &self.keys
            && keys.len() == SNAPSHOT_TASKS
            && frame
                .key
                .span
                .is_some_and(|(_, local)| (1..MAX_TASKS).contains(&local))
            && !keys.contains(&frame.key)
        {
            // Preserve the original sequence on the next retained update.
            // Always forward the root and the final transfer markers.
            return Ok(None);
        }
        let line = frame.line()?;
        if let Some(keys) = &mut self.keys
            && keys.len() < SNAPSHOT_TASKS
        {
            if line.len() <= SNAPSHOT_BYTES / SNAPSHOT_TASKS {
                keys.insert(frame.key);
            } else {
                // A large row might displace a key before the snapshot
                // fills. Fall back to forwarding everything.
                self.keys = None;
            }
        }
        Ok(Some(line))
    }
}

use std::time::Instant;

struct Timeline<'a> {
    input: &'a Input,
    start: Instant,
    cursor: Mutex<Cursor>,
}

impl Timeline<'_> {
    fn now(&self) -> u64 {
        self.start
            .elapsed()
            .as_nanos()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    fn push(&self, frame: Frame) -> bool {
        let mut cursor = self.cursor.lock().unwrap();
        match cursor.encode(frame) {
            Ok(Some(line)) => io::stderr().lock().write_all(&line).is_ok(),
            Ok(None) => true,
            Err(_) => false,
        }
    }

    fn mark(&self, slot: usize, kind: Kind, phase: Phase, elapsed: u64) {
        if self.input.assignment.mode != Mode::Diagnostic {
            return;
        }
        let worker = self.input.worker;
        let parent = self.input.assignment.id.key();
        let mut frame = Frame::new(
            self.input.assignment.identity,
            worker,
            1,
            parent.child(worker, MAX_TASKS + slot),
            kind,
            phase,
            elapsed,
        );
        frame.parent = Some(parent);
        self.push(frame);
    }
}

fn measure<T>(
    clock: Option<&Timeline>,
    slot: usize,
    kind: Kind,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if let Some(clock) = clock {
        clock.mark(slot, kind, Phase::Started, clock.now())
    }
    let result = work();
    if let Some(clock) = clock {
        clock.mark(
            slot,
            kind,
            if result.is_ok() {
                Phase::Completed
            } else {
                Phase::Failed
            },
            clock.now(),
        )
    }
    result
}

fn compute(input: &Input, journal: Option<&Execution>, clock: Option<&Timeline>) -> Result<Json> {
    let artifact = &input.artifact;
    let job = &input.assignment;
    measure(clock, 0, Kind::Reconstruction, || {
        if job.identity.program != artifact.pin() || job.id.run != job.identity.run {
            return Err("inconsistent job identity".into());
        }
        job.id.check()?;
        job.budget.check()?;
        remote::validate_values(&job.args)
    })?;
    let value = match artifact.entry {
        Entry::Plan => {
            let plan = measure(clock, 1, Kind::Compilation, || {
                Plan::compile("pinned.ebo", &artifact.source, &artifact.target)
            })?;
            plan.evaluate_remote(job.id.task, job.args.clone(), journal)?
        }
        Entry::Function if job.id.task == 1 => {
            let program = measure(clock, 1, Kind::Compilation, || {
                remote::link_function(&artifact.source)
            })?;
            remote::call_linked(&program, &artifact.target, job.args.clone(), journal)?
        }
        Entry::Function => return Err("invalid function task".into()),
    };
    measure(clock, 2, Kind::Verification, || {
        remote::validate_values(std::slice::from_ref(&value))
    })?;
    Ok(value)
}
fn execute(input: &Input, log: Option<&Execution>, clock: Option<&Timeline>) -> State {
    let budget = input.assignment.budget;
    let allowance = Allowance {
        bytes: Some(budget.bytes),
        time: Some(Duration::from_millis(budget.milliseconds)),
    };
    let (scope, stop) = memory::read_scope();
    // A private pipe stays open for the entire attempt. EOF also revokes
    // authority if the supervisor exits during execution.
    thread::spawn(move || {
        let mut signal = [0];
        let _ = io::stdin().read_exact(&mut signal);
        stop.cancel();
    });
    let (result, exhausted) =
        memory::within(allowance, || scope.run(|| compute(input, log, clock)));
    if exhausted.is_some() {
        return State::Failed {
            reason: Reason::Budget,
        };
    }
    match result {
        Ok(Ok(value)) => State::Complete { value },
        Ok(Err(_)) => State::Failed {
            reason: Reason::Evaluation,
        },
        Err(_) => State::Failed {
            reason: Reason::Cancelled,
        },
    }
}

fn emit(input: &Input, log: &Execution, finished: &AtomicBool, clock: &Timeline, offset: u64) {
    let assignment = &input.assignment;
    let mut cursor = 0;

    loop {
        let ending = finished.load(Ordering::Acquire);
        let batch = log.read(
            cursor,
            if ending {
                Duration::ZERO
            } else {
                Duration::from_millis(10)
            },
        );
        for event in batch.events {
            cursor = event.sequence;
            if assignment.mode == Mode::Lifecycle && event.phase == Phase::Running {
                continue;
            }
            let mut frame = Frame::local(
                assignment.identity,
                &event,
                Some((input.worker, assignment.id.key())),
            );
            frame.elapsed_ns = frame.elapsed_ns.saturating_add(offset);
            if !clock.push(frame) {
                return;
            }
        }
        if ending || batch.closed {
            return;
        }
    }
}

pub fn run() -> Result<()> {
    memory::configure(None)?;
    let start = Instant::now();
    let input: Input = receive(io::stdin().lock())?;
    let clock = (input.assignment.mode != Mode::Off).then(|| Timeline {
        input: &input,
        start,
        cursor: Mutex::default(),
    });
    let result = if let Some(clock) = clock.as_ref() {
        let offset = clock.now();
        let log = Execution::with_lowered_calls(Some(input.assignment.identity));
        let finished = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| emit(&input, &log, &finished, clock, offset));
            struct Finish<'a>(&'a AtomicBool);
            impl Drop for Finish<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release)
                }
            }
            let _finish = Finish(&finished);
            execute(&input, Some(&log), Some(clock))
        })
    } else {
        execute(&input, None, None)
    };
    measure(clock.as_ref(), 3, Kind::Transfer, || {
        send(io::stdout().lock(), &result)
    })
}
