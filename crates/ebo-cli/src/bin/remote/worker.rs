//! Per-boot command deduplication and observer isolation. A retained id
//! cannot start a second evaluator, even after the result has been released.
use super::*;
use config::{Artifact, Server};
use ebo_runtime::program::{execution::stream::MAX_FRAME, parallel::remote::validate_values};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read},
    net::TcpListener,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use transport::{Acceptor, Role};

const MAX_CONNECTIONS: usize = 32;
const MAX_SLOT_BYTES: usize = 4 << 20;
const MAX_SLOT_FRAMES: usize = 4096;
const MAX_HELD: usize = 12;
const RETAIN: Duration = Duration::from_secs(60);
const SNAPSHOT_TASKS: usize = 256;
const SNAPSHOT_BYTES: usize = 1 << 20;

#[derive(Default)]
struct History {
    frames: Vec<Frame>,
    bytes: usize,
    incomplete: bool,
    snapshot: BTreeMap<ebo_runtime::program::execution::stream::Key, (Frame, usize)>,
    latest_bytes: usize,
    through: usize,
    snapshot_omitted: bool,
}

impl History {
    fn append(&mut self, frame: Frame, bytes: usize) {
        if frame.sequence <= self.through {
            self.incomplete = true;
            return;
        }
        // Keep the root and early spans current even when the recoverable
        // prefix is full. A snapshot cannot repair a contiguous event cursor.
        self.through = frame.sequence;
        self.incomplete |= frame.omitted_tasks > 0;
        let previous = self.snapshot.get(&frame.key).map_or(0, |v| v.1);
        let new_bytes = self.latest_bytes - previous + bytes;
        if (previous > 0 || self.snapshot.len() < SNAPSHOT_TASKS) && new_bytes <= SNAPSHOT_BYTES {
            self.snapshot.insert(frame.key, (frame.clone(), bytes));
            self.latest_bytes = new_bytes;
        } else {
            self.snapshot_omitted = true;
        }
        if frame.sequence != self.frames.len() + 1
            || self.frames.len() >= MAX_SLOT_FRAMES
            || self.bytes + bytes > MAX_SLOT_BYTES
        {
            self.incomplete = true;
            return;
        }
        self.bytes += bytes;
        self.frames.push(frame);
    }

    fn snapshot(&self, ticket: Ticket) -> Response {
        let mut frames = self
            .snapshot
            .values()
            .map(|(f, _)| f.clone())
            .collect::<Vec<_>>();
        frames.sort_unstable_by_key(|f| f.sequence);
        Response::Snapshot {
            ticket,
            frames,
            through: self.through,
            incomplete: self.incomplete || self.snapshot_omitted,
        }
    }

    fn page(&self, ticket: Ticket, after: usize) -> Response {
        let Some(remaining) = self.frames.get(after..) else {
            return reject(Reason::Invalid);
        };
        Response::Page {
            ticket,
            frames: remaining.iter().take(PAGE).cloned().collect(),
            last: self.frames.len(),
            incomplete: self.incomplete,
        }
    }
}

struct Slot {
    ticket: Ticket,
    fingerprint: [u8; 32],
    state: Mutex<State>,
    history: Mutex<History>,
    created: Instant,
    launch_ns: Mutex<Option<u64>>,
    completed: Mutex<Option<Instant>>,
}

impl Slot {
    fn drain(&self, pipe: impl Read, id: RunIdentity) {
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            let n = reader
                .by_ref()
                .take(MAX_FRAME as u64 + 1)
                .read_until(b'\n', &mut bytes);
            if matches!(n, Ok(0)) {
                break;
            }
            if n.is_err() {
                self.history.lock().unwrap().incomplete = true;
                break;
            }
            let record = Frame::parse(&bytes);
            let mut history = self.history.lock().unwrap();
            match record {
                Ok(frame)
                    if frame.identity == id
                        && frame.producer == self.ticket.worker
                        && frame.key.task_id == self.ticket.id.key().task_id
                        && frame.key.attempt_id == self.ticket.id.attempt =>
                {
                    history.append(frame, bytes.len())
                }
                _ => history.incomplete = true,
            }
        }
    }

    fn start(self: &Arc<Self>, job: child::Input, terminate: bool) {
        let slot = self.clone();
        let result = thread::Builder::new()
            .name("ebo-supervisor".into())
            .spawn(move || {
                let response = slot.supervise(job, terminate).unwrap_or(State::Failed {
                    reason: Reason::Lost,
                });
                let mut state = slot.state.lock().unwrap();
                *state = if *state == State::Stopping {
                    State::Failed {
                        reason: Reason::Cancelled,
                    }
                } else {
                    response
                };
                *slot.completed.lock().unwrap() = Some(Instant::now());
            });
        if result.is_err() {
            *self.state.lock().unwrap() = State::Failed {
                reason: Reason::Capacity,
            };
            *self.completed.lock().unwrap() = Some(Instant::now());
        }
    }

    fn supervise(&self, job: child::Input, terminate: bool) -> Result<State> {
        let exe = std::env::current_exe().map_err(|_| "worker path")?;
        let mut child = Command::new(exe)
            .arg("evaluate-stdio")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "spawn failed")?;
        if job.assignment.mode == Mode::Diagnostic {
            *self.launch_ns.lock().unwrap() = Some(
                self.created
                    .elapsed()
                    .as_nanos()
                    .try_into()
                    .unwrap_or(u64::MAX),
            );
        }
        let mut input = child.stdin.take().ok_or("missing input")?;
        let output = child.stdout.take().ok_or("missing result pipe")?;
        let pipe = child.stderr.take().ok_or("missing event pipe")?;
        let deadline = self.created + Duration::from_millis(job.assignment.budget.milliseconds);
        let identity = job.assignment.identity;
        let observed = job.assignment.mode != Mode::Off;
        thread::scope(|scope| {
            let read = scope.spawn(move || receive::<_, State>(output));
            let events = scope.spawn(move || self.drain(pipe, identity));
            // Keep a stalled child from blocking the supervisor during
            // input reconstruction. Even a full stdin pipe must leave the
            // host free to enforce its deadline and termination policy.
            let (revoke, revoked) = std::sync::mpsc::channel::<()>();
            let mut control = Some(revoke);
            scope.spawn(move || {
                if send(&mut input, &job).is_ok() {
                    let _ = revoked.recv();
                }
                // EOF cancels at the evaluator's existing safe points.
                drop(input);
            });
            let mut stop = None;
            let mut expired = false;
            let status = loop {
                if let Some(status) = child.try_wait().map_err(|_| "worker wait failed")? {
                    break status;
                }
                if stop.is_none() {
                    expired = Instant::now() >= deadline;
                    if *self.state.lock().unwrap() == State::Stopping || expired {
                        drop(control.take());
                        stop = Some(Instant::now());
                    }
                }
                if terminate && stop.is_some_and(|t| t.elapsed() >= Duration::from_millis(250)) {
                    let _ = child.kill();
                }
                thread::sleep(Duration::from_millis(2));
            };
            drop(control);
            let _ = events.join();
            if observed {
                let mut history = self.history.lock().unwrap();
                if history.frames.is_empty() || !status.success() {
                    history.incomplete = true
                }
            }
            if expired {
                return Ok(State::Failed {
                    reason: Reason::Budget,
                });
            }
            if !status.success() {
                return Err("lost worker".into());
            }
            let result = read.join().map_err(|_| "invalid worker response")??;
            if !result.terminal() {
                return Err("nonterminal outcome".into());
            }
            Ok(result)
        })
    }
}

#[derive(Default)]
struct Jobs {
    held: BTreeMap<Id, Arc<Slot>>,
    retired: BTreeSet<Id>,
}

impl Jobs {
    fn expire(&mut self) {
        // Reclaim abandoned receipts on the next request. Tombstones live
        // until boot rotation, so an expired id can never run twice.
        self.held.retain(|id, slot| {
            if slot
                .completed
                .lock()
                .unwrap()
                .is_some_and(|at| at.elapsed() >= RETAIN)
            {
                self.retired.insert(*id);
                false
            } else {
                true
            }
        });
    }
}

struct Host {
    config: Server,
    runtime: [u8; 32],
    boot: [u8; 16],
    artifact: Artifact,
    jobs: Mutex<Jobs>,
}

fn reject(reason: Reason) -> Response {
    Response::Rejected { reason }
}

impl Host {
    fn submit(&self, job: Assignment) -> Response {
        if job.boot != self.boot {
            return reject(Reason::Stale);
        }
        if job.id.check().is_err()
            || job.id.run != job.identity.run
            || job.identity.program != self.artifact.pin()
            || job.identity.runtime != self.runtime
            || (self.artifact.entry == Entry::Function && job.id.task != 1)
        {
            return reject(Reason::Incompatible);
        }
        if !self.config.budget.permits(job.budget)
            || (job.mode == Mode::Diagnostic && !self.config.diagnostic)
        {
            return reject(Reason::Unauthorized);
        }
        if validate_values(&job.args).is_err() {
            return reject(Reason::Invalid);
        }
        let Ok(encoded) = serde_json::to_vec(&job) else {
            return reject(Reason::Invalid);
        };
        let fingerprint: [u8; 32] = Sha256::digest(encoded).into();
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(slot) = jobs.held.get(&job.id) {
            if slot.fingerprint != fingerprint {
                return reject(Reason::Conflict);
            }
            return Response::Admitted {
                ticket: slot.ticket,
            };
        }
        if jobs.retired.contains(&job.id) {
            return reject(Reason::Stale);
        }
        if jobs.held.len() >= MAX_HELD
            || jobs.retired.len() + jobs.held.len() >= MAX_JOBS
            || jobs
                .held
                .values()
                .filter(|s| !s.state.lock().unwrap().terminal())
                .count()
                >= self.config.capacity
        {
            return reject(Reason::Capacity);
        }
        // The producer is the isolated evaluator, not its long-lived host.
        let Ok(bytes) = config::random() else {
            return reject(Reason::Lost);
        };
        let epoch = (u64::from_le_bytes(bytes) & ((1 << 53) - 1)).max(1);
        let worker = Producer::worker(self.config.worker_id, epoch);
        let ticket = Ticket {
            id: job.id,
            boot: self.boot,
            worker,
        };
        let slot = Arc::new(Slot {
            ticket,
            fingerprint,
            state: Mutex::new(State::Running),
            history: Mutex::new(History::default()),
            created: Instant::now(),
            launch_ns: Mutex::new(None),
            completed: Mutex::new(None),
        });
        jobs.held.insert(job.id, slot.clone());
        drop(jobs);
        slot.start(
            child::Input {
                artifact: self.artifact.clone(),
                assignment: job,
                worker,
            },
            self.config.allow_terminate,
        );
        Response::Admitted { ticket }
    }

    fn handle(&self, role: Role, request: Request) -> Response {
        if role != Role::Controller
            && !matches!(request, Request::Events { .. } | Request::Snapshot { .. })
        {
            return reject(Reason::Unauthorized);
        }
        self.jobs.lock().unwrap().expire();
        match request {
            Request::Hello => Response::Hello {
                boot: self.boot,
                worker_id: self.config.worker_id,
                program: self.artifact.pin(),
                runtime: self.runtime,
                budget: self.config.budget,
                diagnostic: self.config.diagnostic,
                max_message: MAX_MESSAGE,
                entry: self.artifact.entry,
            },
            Request::Submit { job } => self.submit(*job),
            Request::Cancel { id, boot } => {
                if boot != self.boot || id.check().is_err() {
                    return reject(Reason::Stale);
                }
                let mut jobs = self.jobs.lock().unwrap();
                let stopped = if let Some(slot) = jobs.held.get(&id) {
                    let mut state = slot.state.lock().unwrap();
                    let stopped = state.terminal();
                    if !stopped {
                        *state = State::Stopping
                    }
                    stopped
                } else {
                    if jobs.retired.len() + jobs.held.len() >= MAX_JOBS
                        && !jobs.retired.contains(&id)
                    {
                        return reject(Reason::Capacity);
                    }
                    // Cancel can arrive before Submit. Tombstone the id.
                    jobs.retired.insert(id);
                    true
                };
                Response::Cancellation { id, stopped }
            }
            Request::Events { ticket, .. }
            | Request::Snapshot { ticket }
            | Request::Poll { ticket }
            | Request::Release { ticket } => {
                let mut jobs = self.jobs.lock().unwrap();
                let Some(slot) = jobs.held.get(&ticket.id).cloned() else {
                    return reject(Reason::Stale);
                };
                if ticket != slot.ticket {
                    return reject(Reason::Stale);
                }
                if matches!(request, Request::Release { .. }) {
                    if !slot.state.lock().unwrap().terminal() {
                        return reject(Reason::Conflict);
                    }
                    jobs.held.remove(&ticket.id);
                    jobs.retired.insert(ticket.id);
                    return Response::Released;
                }
                drop(jobs);
                if matches!(request, Request::Snapshot { .. }) {
                    return slot.history.lock().unwrap().snapshot(ticket);
                }
                if let Request::Events { after, .. } = request {
                    return slot.history.lock().unwrap().page(ticket, after);
                }
                let state = slot.state.lock().unwrap().clone();
                let log = slot.history.lock().unwrap();
                Response::Status {
                    ticket,
                    state,
                    launch_ns: *slot.launch_ns.lock().unwrap(),
                    last: log.frames.len(),
                    incomplete: log.incomplete,
                }
            }
        }
    }
}

pub fn serve(config: Server) -> Result<()> {
    config.check()?;
    let listener = TcpListener::bind(config.listen).map_err(|_| "cannot bind approved endpoint")?;
    let tls = Arc::new(Acceptor::new(&config)?);
    let host = Arc::new(Host {
        artifact: config.program.load()?,
        runtime: config::runtime()?,
        boot: config::random()?,
        jobs: Mutex::new(Jobs::default()),
        config,
    });
    let clients = Arc::new(AtomicUsize::new(0));
    println!(
        "{}",
        listener
            .local_addr()
            .map_err(|_| "missing listen address")?
    );
    for socket in listener.incoming().flatten() {
        if clients.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            clients.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let active = clients.clone();
        let host = host.clone();
        let tls = tls.clone();
        let started = thread::Builder::new()
            .name("ebo-remote-request".into())
            .spawn(move || {
                struct Guard(Arc<AtomicUsize>);
                impl Drop for Guard {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _guard = Guard(active);
                let _ = tls.accept(socket, |role, request| host.handle(role, request));
            });
        if started.is_err() {
            clients.fetch_sub(1, Ordering::AcqRel);
        }
    }
    Ok(())
}
