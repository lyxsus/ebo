use super::*;
use config::{Artifact, Client};
use ebo_runtime::{
    memory::{self, Allowance},
    program::{
        execution::Execution,
        parallel::{
            Plan,
            remote::{self, Placement},
        },
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use trace::Trace;
use transport::Connection;

struct Peer {
    channel: Connection,
    worker_id: usize,
    boot: [u8; 16],
}

struct Controller {
    peers: Vec<Peer>,
    budget: Budget,
    retries: usize,
    entry: Entry,
    trace: Arc<Trace>,
    pending: Mutex<BTreeMap<usize, Id>>,
    drains: Mutex<Vec<mpsc::Receiver<()>>>,
}

impl Controller {
    fn connect(config: &Client, artifact: &Artifact, trace: Arc<Trace>) -> Result<Self> {
        let tls = config.tls.client()?;
        let mut peers = Vec::new();
        let mut workers = BTreeSet::new();
        for endpoint in &config.workers {
            let channel = Connection::new(tls.clone(), endpoint)?;
            let Response::Hello {
                boot,
                worker_id,
                program,
                runtime,
                budget,
                diagnostic,
                max_message,
                entry,
            } = channel.request(&Request::Hello)?
            else {
                return Err("worker refused negotiation".into());
            };
            if trace.identity.runtime != runtime
                || trace.identity.program != program
                || entry != artifact.entry
                || !budget.permits(config.budget)
                || !workers.insert(worker_id)
                || max_message != MAX_MESSAGE
                || (config.mode == Mode::Diagnostic && !diagnostic)
            {
                return Err("incompatible program, runtime, worker, budget or capability".into());
            }
            peers.push(Peer {
                channel,
                worker_id,
                boot,
            });
        }
        Ok(Self {
            peers,
            budget: config.budget,
            retries: config.retries,
            entry: artifact.entry,
            trace,
            pending: Mutex::new(BTreeMap::new()),
            drains: Mutex::new(Vec::new()),
        })
    }

    fn event(&self, id: Id, phase: Phase) {
        self.outcome(id, phase, None);
    }

    fn outcome(&self, id: Id, phase: Phase, reason: Option<Reason>) {
        let parent = if self.entry == Entry::Plan {
            id.task
        } else {
            0
        };
        self.trace.record_reason(
            id.key(),
            Some(Key::task(parent, 1)),
            Kind::Remote,
            phase,
            reason,
        );
    }

    fn issue(&self, peer: &Peer, id: Id, inputs: &[Json]) -> std::result::Result<Ticket, Reason> {
        let message = Request::Submit {
            job: Box::new(Assignment {
                id,
                identity: self.trace.identity,
                boot: peer.boot,
                mode: self.trace.mode,
                budget: self.budget,
                args: inputs.to_vec(),
            }),
        };
        // Retry the same command on a lost acknowledgement. The server
        // returns the same ticket, or rejects a different command at this id.
        let answer = peer
            .channel
            .request(&message)
            .or_else(|_| peer.channel.request(&message))
            .map_err(|_| Reason::Lost)?;
        match answer {
            Response::Admitted { ticket }
                if ticket.id == id
                    && ticket.boot == peer.boot
                    && ticket.worker.worker_id == Some(peer.worker_id)
                    && ticket.worker.worker_epoch != 0 =>
            {
                Ok(ticket)
            }
            Response::Rejected { reason } => Err(reason),
            _ => Err(Reason::Invalid),
        }
    }

    fn poll(&self, peer: &Peer, ticket: Ticket) -> std::result::Result<Json, Reason> {
        let deadline = Instant::now()
            + Duration::from_millis(self.budget.milliseconds)
            + Duration::from_secs(2);
        let mut failures = 0;
        while Instant::now() < deadline {
            if self.cancelled() {
                return Err(Reason::Cancelled);
            }
            let sent = self.trace.now();
            let heartbeat = peer.channel.request(&Request::Poll { ticket });
            match heartbeat {
                Ok(Response::Status {
                    ticket: echo,
                    state,
                    incomplete,
                    launch_ns,
                    ..
                }) if echo == ticket => {
                    failures = 0;
                    if state.terminal() && self.trace.mode == Mode::Diagnostic {
                        // Round trip of the terminal poll, not one-way network delay.
                        let id = ticket.id;
                        self.trace.interval(
                            Key::task(MAX_TASKS + 768 + id.task, id.attempt),
                            id.key(),
                            Kind::Receipt,
                            sent,
                            true,
                            launch_ns,
                        );
                    }
                    if incomplete {
                        self.trace.incomplete.store(true, Ordering::Relaxed)
                    }
                    match state {
                        State::Complete { value } => return Ok(value),
                        State::Running => {}
                        State::Stopping => return Err(Reason::Cancelled),
                        State::Failed { reason } => return Err(reason),
                    }
                }
                Ok(Response::Rejected {
                    reason: Reason::Stale,
                }) => return Err(Reason::Lost),
                Err(_) if failures < 1 => failures += 1,
                Err(_) => return Err(Reason::Lost),
                _ => return Err(Reason::Invalid),
            }
            thread::sleep(Duration::from_millis(6));
        }
        Err(Reason::Budget)
    }

    fn exchange(&self, peer: &Peer, id: Id, inputs: &[Json]) -> std::result::Result<Json, Reason> {
        let dispatched = self.trace.now();
        let admission = Key::task(MAX_TASKS + 512 + id.task, id.attempt);
        let receipt = self.issue(peer, id, inputs);
        if self.trace.mode == Mode::Diagnostic {
            // Emit the queue boundary on the coordinator clock.
            self.trace.interval(
                admission,
                id.key(),
                Kind::Admission,
                dispatched,
                receipt.is_ok(),
                None,
            );
        }
        let ticket = receipt?;
        self.event(id, Phase::Waiting);
        let done = Arc::new(AtomicBool::new(false));
        let mut subscribed = false;
        if self.trace.mode != Mode::Off {
            let trace = self.trace.clone();
            let channel = peer.channel.clone();
            let complete = done.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            self.drains.lock().unwrap().push(rx);
            let drain = thread::Builder::new()
                .name("ebo-remote-observer".into())
                .spawn(move || {
                    trace.collect(&channel, ticket, dispatched, &complete);
                    if complete.load(Ordering::Acquire) {
                        let _ = channel.request(&Request::Release { ticket });
                    }
                    let _ = tx.send(());
                });
            subscribed = drain.is_ok();
            if drain.is_err() {
                self.trace.incomplete.store(true, Ordering::Relaxed)
            }
        }
        let result = self.poll(peer, ticket);
        done.store(true, Ordering::Release);
        if !subscribed {
            let _ = peer.channel.request(&Request::Release { ticket });
        }
        result
    }

    fn finish(&self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        for receiver in self.drains.lock().unwrap().drain(..) {
            if receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_err()
            {
                self.trace.incomplete.store(true, Ordering::Relaxed);
            }
        }
        if self.trace.incomplete.load(Ordering::Relaxed) {
            self.trace.gap();
            eprintln!("warning: incomplete worker observation")
        }
    }

    fn function(&self, artifact: &Artifact, inputs: Vec<Json>) -> Result<Json> {
        self.trace
            .record(Key::task(0, 1), None, Kind::Evaluation, Phase::Started);
        let result = (|| {
            let response = self.dispatch(0, 1, &inputs);
            if self.cancelled() {
                return Err("remote execution cancelled".into());
            }
            // Only a worker evaluation error is reproduced for the caller.
            // A failed authorization or grant never triggers local execution.
            if let Err(error) = &response
                && error != "remote Evaluation"
            {
                return Err(error.clone());
            }
            let key = Key::task(1, 1);
            self.trace
                .record(key, Some(Key::task(0, 1)), Kind::Reference, Phase::Started);
            let (reference, limit) = memory::within(
                Allowance {
                    time: Some(Duration::from_millis(self.budget.milliseconds)),
                    bytes: Some(self.budget.bytes),
                },
                || remote::call(&artifact.source, &artifact.target, inputs, None),
            );
            let matches = limit.is_none() && reference.is_ok() && reference == response;
            self.trace.record(
                key,
                Some(Key::task(0, 1)),
                Kind::Reference,
                if matches {
                    Phase::Completed
                } else {
                    Phase::Failed
                },
            );
            if let Some(problem) = limit {
                return Err(problem);
            }
            let reference = reference?;
            let value = response?;
            if reference != value {
                return Err("remote result disagrees with independent evaluation".into());
            }
            self.verified(1, &value)?;
            Ok(value)
        })();
        self.trace.record(
            Key::task(0, 1),
            None,
            Kind::Evaluation,
            if result.is_ok() {
                Phase::Completed
            } else {
                Phase::Failed
            },
        );
        result
    }

    fn run(&self, artifact: &Artifact, inputs: Vec<Json>) -> Result<Json> {
        match artifact.entry {
            Entry::Function => self.function(artifact, inputs),
            Entry::Plan => {
                if !inputs.is_empty() {
                    return Err("a closed plan takes no host inputs".into());
                }
                let plan = Plan::compile("pinned.ebo", &artifact.source, &artifact.target)?;
                let workers = self.peers.len();
                if self.trace.mode == Mode::Off {
                    return plan.run_remote(workers, self, None).map(|run| run.value);
                }
                let journal = Execution::pinned(self.trace.identity);
                let start = self.trace.now();
                thread::scope(|scope| {
                    scope.spawn(|| self.trace.plan(&journal, start));
                    plan.run_remote(workers, self, Some(&journal))
                        .map(|run| run.value)
                })
            }
        }
    }
}

impl Placement for Controller {
    fn dispatch(&self, lane: usize, task: usize, inputs: &[Json]) -> Result<Json> {
        for retry in 0..=self.retries {
            let id = Id {
                run: self.trace.identity.run,
                task,
                attempt: retry + 1,
            };
            let peer = &self.peers[(lane + retry) % self.peers.len()];
            self.event(id, Phase::Started);
            match self.exchange(peer, id, inputs) {
                Ok(value) => {
                    self.pending.lock().unwrap().insert(task, id);
                    return Ok(value);
                }
                Err(reason) => {
                    let retryable = matches!(reason, Reason::Lost | Reason::Capacity);
                    self.outcome(
                        id,
                        if retryable {
                            Phase::Lost
                        } else {
                            Phase::Failed
                        },
                        Some(reason),
                    );
                    if !retryable || retry == self.retries {
                        return Err(format!("remote {reason:?}"));
                    }
                }
            }
        }
        Err("retry limit".into())
    }

    fn verified(&self, task: usize, _value: &Json) -> Result<()> {
        let id = self
            .pending
            .lock()
            .unwrap()
            .remove(&task)
            .ok_or("no active attempt")?;
        self.event(id, Phase::Accepted);
        Ok(())
    }
}

pub fn run(config: Client, inputs: Vec<Json>, directory: &Path) -> Result<Json> {
    config.check()?;
    remote::validate_values(&inputs)?;
    let artifact = config.program.load()?;
    let identity = observe::identity(artifact.pin())?;
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(directory)
        .map_err(|_| "expected a new private run directory")?;
    let writer = (config.mode != Mode::Off)
        .then(|| observe::Writer::open(&directory.join("events.ndjson")))
        .transpose()?;
    let trace = Arc::new(Trace::new(
        identity,
        config.mode,
        writer.as_ref().map(|w| w.output.clone()),
    ));
    let result = (|| {
        let controller = Controller::connect(&config, &artifact, trace)?;
        let result = controller.run(&artifact, inputs);
        controller.finish();
        result
    })();
    if let Some(writer) = writer {
        writer.finish()
    }
    result
}
