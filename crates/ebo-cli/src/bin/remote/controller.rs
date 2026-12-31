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
    ledger: ledger::Ledger,
    pending: Mutex<BTreeMap<usize, (Id, [u8; 32])>>,
    drains: Mutex<Vec<mpsc::Receiver<()>>>,
}

impl Controller {
    fn connect(config: &Client, artifact: &Artifact, identity: RunIdentity) -> Result<Vec<Peer>> {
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
            if identity.runtime != runtime
                || identity.program != program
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
        Ok(peers)
    }

    fn new(
        config: &Client,
        artifact: &Artifact,
        peers: Vec<Peer>,
        trace: Arc<Trace>,
        ledger: ledger::Ledger,
    ) -> Self {
        Self {
            peers,
            budget: config.budget,
            retries: config.retries,
            entry: artifact.entry,
            trace,
            ledger,
            pending: Mutex::new(BTreeMap::new()),
            drains: Mutex::new(Vec::new()),
        }
    }

    fn event(&self, id: Id, phase: Phase) {
        self.outcome(id, phase, None);
    }

    fn outcome(&self, id: Id, phase: Phase, reason: Option<Reason>) {
        self.trace
            .record_reason(id.key(), Some(self.parent(id)), Kind::Remote, phase, reason);
    }

    fn parent(&self, id: Id) -> Key {
        let parent = if self.entry == Entry::Plan {
            id.task
        } else {
            0
        };
        Key::task(parent, 1)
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
        self.trace.admitted(ticket, self.parent(id));
        let mut observer = None;
        if self.trace.mode != Mode::Off {
            // The last of polling and collection to finish owns release.
            // This also handles a collector that gives up before completion.
            let done = Arc::new(AtomicBool::new(false));
            let trace = self.trace.clone();
            let channel = peer.channel.clone();
            let complete = done.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            let drain = thread::Builder::new()
                .name("ebo-remote-observer".into())
                .spawn(move || {
                    trace.collect(&channel, ticket, dispatched, &complete);
                    if complete.swap(true, Ordering::AcqRel) {
                        let _ = channel.request(&Request::Release { ticket });
                    }
                    let _ = tx.send(());
                });
            if let Ok(handle) = drain {
                self.drains.lock().unwrap().push(rx);
                observer = Some((handle, done));
            } else {
                self.trace.incomplete.store(true, Ordering::Relaxed)
            }
        }
        let result = self.poll(peer, ticket);
        if let Some((handle, done)) = observer
            && !done.swap(true, Ordering::AcqRel)
        {
            // Wake even if the collector has not yet reached park_timeout.
            handle.thread().unpark();
        } else {
            let _ = peer.channel.request(&Request::Release { ticket });
        }
        result
    }

    fn stop(&self, route: ledger::Pending) -> cancellation::Stop {
        let key = Key::task(MAX_TASKS + 1024 + route.id.task, route.id.attempt);
        cancellation::confirm(&self.peers[route.index].channel, route, |phase| {
            self.trace
                .record(key, Some(route.id.key()), Kind::Cancellation, phase)
        })
    }

    fn recover(&self) -> Result<()> {
        // Revoke any outstanding attempt before retry. An old worker boot
        // cannot attest that the earlier process was stopped.
        let (pending, through) = self.ledger.recovery()?;
        for route in pending {
            // Recovery can revalidate checked values, but it cannot
            // reconstruct the old process's uncollected observation suffix.
            self.trace.incomplete.store(true, Ordering::Relaxed);
            if self.stop(route) == cancellation::Stop::Stopped {
                self.ledger.retire(route.id)?;
            }
            self.outcome(route.id, Phase::Lost, Some(Reason::Lost));
        }
        // The previous controller may have durably accepted an answer
        // just before it died. Its observer could then never release the
        // terminal ticket. Retire only the old checkpoint's attempts.
        // Cleanup failure leaves the host's normal expiry in effect and
        // must not invalidate an independently checked receipt.
        if !through.is_empty() {
            for peer in &self.peers {
                let result = peer.channel.request(&Request::Reclaim {
                    run: self.ledger.identity.run,
                    boot: peer.boot,
                    through: through.iter().map(|(&task, &last)| (task, last)).collect(),
                });
                if !matches!(result, Ok(Response::Reclaimed { released: 0 })) {
                    self.trace.incomplete.store(true, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }

    fn finish(&self) {
        for (id, _) in self.pending.lock().unwrap().values() {
            self.event(
                *id,
                if self.cancelled() {
                    Phase::Cancelled
                } else {
                    Phase::Failed
                },
            );
        }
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
            if self.cancelled() {
                Phase::Cancelled
            } else if result.is_ok() {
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
            let index = (lane + retry) % self.peers.len();
            let peer = &self.peers[index];
            let input = ledger::digest(&inputs)?;
            let route = match self
                .ledger
                .begin(task, index, peer.worker_id, peer.boot, inputs)?
            {
                ledger::Decision::Cached(id, value) => {
                    self.pending.lock().unwrap().insert(task, (id, input));
                    return Ok(value);
                }
                ledger::Decision::Launch(route) => route,
            };
            let id = route.id;
            self.event(id, Phase::Started);
            match self.exchange(peer, id, inputs) {
                Ok(value) => {
                    self.pending.lock().unwrap().insert(task, (id, input));
                    return Ok(value);
                }
                Err(reason) => {
                    if self.cancelled() || reason == Reason::Cancelled {
                        let stop = self.stop(route);
                        self.event(
                            id,
                            if stop == cancellation::Stop::Stopped {
                                Phase::Cancelled
                            } else {
                                Phase::Lost
                            },
                        );
                        return Err("remote execution cancelled".into());
                    }
                    let retryable = matches!(reason, Reason::Lost | Reason::Capacity);
                    if !matches!(reason, Reason::Lost | Reason::Budget)
                        || self.stop(route) == cancellation::Stop::Stopped
                    {
                        self.ledger.retire(id)?;
                    }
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

    fn cancelled(&self) -> bool {
        self.ledger.cancelled()
    }

    fn verified(&self, task: usize, value: &Json) -> Result<()> {
        let (id, input) = *self
            .pending
            .lock()
            .unwrap()
            .get(&task)
            .ok_or("no active attempt")?;
        let accepted = self
            .ledger
            .accept(id, input, value, self.entry == Entry::Function)?;
        self.pending.lock().unwrap().remove(&task);
        self.event(
            id,
            if accepted {
                Phase::Accepted
            } else {
                Phase::Replayed
            },
        );
        Ok(())
    }
}

pub fn run(config: Client, inputs: Vec<Json>, directory: &Path, resume: bool) -> Result<Json> {
    config.check()?;
    remote::validate_values(&inputs)?;
    let artifact = config.program.load()?;
    let ledger = ledger::Ledger::open(directory, &config, &inputs, resume)?;
    if ledger.identity.program != artifact.pin() {
        return Err("artifact changed during admission".into());
    }
    let peers = Controller::connect(&config, &artifact, ledger.identity)?;
    if resume {
        ledger.activate()?;
    }
    let writer = (config.mode != Mode::Off)
        .then(|| observe::Writer::open(&ledger.trace_path()))
        .transpose()?;
    let trace = Arc::new(Trace::new(
        ledger.identity,
        config.mode,
        writer.as_ref().map(|w| w.output.clone()),
        ledger.interval,
    ));
    let result = (|| {
        let controller = Controller::new(&config, &artifact, peers, trace, ledger);
        if resume {
            controller.recover()?;
        }
        let result = controller.run(&artifact, inputs).and_then(|value| {
            if controller.entry == Entry::Plan {
                controller.ledger.publish()?;
            }
            Ok(value)
        });
        // Draining telemetry must never decide whether a concurrent
        // cancellation precedes logical publication.
        controller.finish();
        let value = result?;
        if !controller.ledger.owner_active()? {
            return Err("original consumer cancelled".into());
        }
        Ok(value)
    })();
    if let Some(writer) = writer {
        writer.finish()
    }
    result
}
