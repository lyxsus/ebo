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

fn compute(input: &Input, journal: Option<&Execution>) -> Result<Json> {
    let artifact = &input.artifact;
    let job = &input.assignment;
    if job.identity.program != artifact.pin() || job.id.run != job.identity.run {
        return Err("inconsistent job identity".into());
    }
    job.id.check()?;
    job.budget.check()?;
    match artifact.entry {
        Entry::Plan => Plan::compile("pinned.ebo", &artifact.source, &artifact.target)?
            .evaluate_remote(job.id.task, job.args.clone(), journal),
        Entry::Function if job.id.task == 1 => remote::call(
            &artifact.source,
            &artifact.target,
            job.args.clone(),
            journal,
        ),
        Entry::Function => Err("invalid function task".into()),
    }
}

fn execute(input: &Input, log: Option<&Execution>) -> State {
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
    let (result, exhausted) = memory::within(allowance, || scope.run(|| compute(input, log)));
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

fn emit(input: &Input, log: &Execution, finished: &AtomicBool) {
    let assignment = &input.assignment;
    let mut cursor = 0;
    let mut sequence = 0;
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
            sequence += 1;
            frame.sequence = sequence;
            let Ok(line) = frame.line() else { continue };
            if io::stderr().lock().write_all(&line).is_err() {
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
    let input: Input = receive(io::stdin().lock())?;
    let result = if input.assignment.mode == Mode::Off {
        execute(&input, None)
    } else {
        let log = Execution::with_lowered_calls(Some(input.assignment.identity));
        let finished = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| emit(&input, &log, &finished));
            struct Finish<'a>(&'a AtomicBool);
            impl Drop for Finish<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release)
                }
            }
            let _finish = Finish(&finished);
            execute(&input, Some(&log))
        })
    };
    send(io::stdout().lock(), &result)
}
