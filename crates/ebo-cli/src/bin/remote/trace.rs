use super::*;
use ebo_runtime::program::execution::{
    Execution,
    stream::{MAX_FRAME, Replay},
};
use observe::Output;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use transport::Connection;

pub struct Trace {
    pub identity: RunIdentity,
    pub mode: Mode,
    start: Instant,
    sequence: Mutex<usize>,
    interval: u64,
    output: Option<Output>,
    pub incomplete: AtomicBool,
}

impl Trace {
    pub fn new(identity: RunIdentity, mode: Mode, output: Option<Output>, interval: u64) -> Self {
        Self {
            identity,
            mode,
            start: Instant::now(),
            sequence: Mutex::new(0),
            interval,
            output,
            incomplete: AtomicBool::new(false),
        }
    }

    fn coordinator(&self, mut frame: Frame) {
        if let Some(output) = &self.output {
            let mut sequence = self.sequence.lock().unwrap();
            *sequence += 1;
            frame.sequence = *sequence;
            frame.producer.worker_epoch = self.interval;
            if !output.emit(frame) {
                self.incomplete.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn now(&self) -> u64 {
        self.start
            .elapsed()
            .as_nanos()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    pub fn record(&self, key: Key, parent: Option<Key>, kind: Kind, phase: Phase) {
        self.record_reason(key, parent, kind, phase, None)
    }

    pub fn record_reason(
        &self,
        key: Key,
        parent: Option<Key>,
        kind: Kind,
        phase: Phase,
        reason: Option<Reason>,
    ) {
        if self.output.is_none() {
            return;
        }
        let mut frame = Frame::new(
            self.identity,
            Producer::COORDINATOR,
            1,
            key,
            kind,
            phase,
            self.now(),
        );
        frame.parent = parent;
        frame.reason = reason;
        if kind == Kind::Remote && key.attempt_id > 1 {
            frame
                .retry_of
                .push(Key::task(key.task_id, key.attempt_id - 1));
        }
        self.coordinator(frame)
    }

    pub fn admitted(&self, ticket: Ticket, parent: Key) {
        if self.output.is_none() {
            return;
        }
        let mut frame = Frame::new(
            self.identity,
            Producer::COORDINATOR,
            1,
            ticket.id.key(),
            Kind::Remote,
            Phase::Waiting,
            self.now(),
        );
        frame.parent = Some(parent);
        frame.assigned = Some(ticket.worker);
        if ticket.id.attempt > 1 {
            frame
                .retry_of
                .push(Key::task(frame.key.task_id, ticket.id.attempt - 1));
        }
        self.coordinator(frame)
    }

    pub fn interval(
        &self,
        key: Key,
        parent: Key,
        kind: Kind,
        start: u64,
        ok: bool,
        launch: Option<u64>,
    ) {
        if self.output.is_none() {
            return;
        }
        let mut event = Frame::new(
            self.identity,
            Producer::COORDINATOR,
            1,
            key,
            kind,
            Phase::Started,
            start,
        );
        event.parent = Some(parent);
        self.coordinator(event.clone());
        event.elapsed_ns = self.now();
        event.launch_ns = launch;
        event.phase = if ok { Phase::Completed } else { Phase::Failed };
        self.coordinator(event);
    }

    pub fn gap(&self) {
        if self.output.is_none() {
            return;
        }
        let mut frame = Frame::new(
            self.identity,
            Producer::COORDINATOR,
            1,
            Key::task(MAX_TASKS + 300, 1),
            Kind::Coverage,
            Phase::Residual,
            self.now(),
        );
        frame.parent = Some(Key::task(0, 1));
        // No fabricated count. The loss may be in a pipe or a queue, and
        // task identities and their denominator may be unknown.
        self.coordinator(frame);
    }

    pub fn plan(&self, journal: &Execution, offset: u64) {
        let mut cursor = 0;
        loop {
            let batch = journal.read(cursor, Duration::from_millis(100));
            for event in batch.events {
                cursor = event.sequence;
                let mut frame = Frame::local(self.identity, &event, None);
                frame.elapsed_ns = frame.elapsed_ns.saturating_add(offset);
                self.coordinator(frame);
            }
            if batch.closed {
                break;
            }
        }
    }

    /// A telemetry outage cannot veto a verified receipt. Each page has a
    /// producer-local cursor. Never skip an undelivered page on reconnect.
    pub fn collect(
        &self,
        connection: &Connection,
        ticket: Ticket,
        dispatched: u64,
        done: &AtomicBool,
    ) {
        let Some(output) = &self.output else { return };
        let mut cursor = 0;
        let mut alignment = None;
        let mut retries = 0;
        let mut drain = None;
        loop {
            let final_page = done.load(Ordering::Acquire);
            if final_page
                && drain.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2)
            {
                break;
            }
            let response = connection.request(&Request::Events {
                ticket,
                after: cursor,
                limit: Some(MAX_PAGE),
            });
            match response {
                Ok(Response::Page {
                    ticket: assigned,
                    frames,
                    last,
                    incomplete,
                }) if ticket == assigned
                    && frames.len() <= MAX_PAGE
                    && last >= cursor
                    && last - cursor >= frames.len()
                    && (last == cursor || !frames.is_empty()) =>
                {
                    retries = 0;
                    if incomplete {
                        self.incomplete.store(true, Ordering::Relaxed)
                    }
                    for mut frame in frames {
                        if alignment.is_none() {
                            alignment = ebo_runtime::program::execution::stream::Alignment::bracket(
                                dispatched,
                                self.now(),
                            );
                        }
                        // Never accept a worker's assertion about a different clock.
                        frame.alignment = alignment;
                        if frame.identity != self.identity
                            || frame.producer != ticket.worker
                            || frame.sequence != cursor + 1
                            || frame.key.task_id != ticket.id.key().task_id
                            || frame.key.attempt_id != ticket.id.attempt
                            || frame.validate().is_err()
                        {
                            self.incomplete.store(true, Ordering::Relaxed);
                            return;
                        }
                        if !output.emit(frame) {
                            self.incomplete.store(true, Ordering::Relaxed);
                        }
                        cursor += 1;
                    }
                    if cursor < last {
                        continue;
                    }
                    if final_page && incomplete {
                        break;
                    }
                    if final_page && cursor > 0 {
                        return;
                    }
                    if final_page {
                        break;
                    }
                }
                Err(_) if retries < 2 && !final_page => {
                    retries += 1;
                }
                _ => break,
            }
            std::thread::park_timeout(Duration::from_millis(8));
        }
        self.incomplete.store(true, Ordering::Relaxed);
        if done.load(Ordering::Acquire)
            && let Ok(Response::Snapshot {
                ticket: echo,
                frames,
                through,
                ..
            }) = connection.request(&Request::Snapshot { ticket })
            && echo == ticket
            && through >= cursor
            && frames.len() <= 256
        {
            for mut frame in frames {
                frame.alignment = alignment;
                if frame.sequence > cursor
                    && frame.sequence <= through
                    && frame.identity == self.identity
                    && frame.producer == ticket.worker
                    && frame.key.task_id == ticket.id.key().task_id
                    && frame.key.attempt_id == ticket.id.attempt
                    && frame.validate().is_ok()
                {
                    if !output.emit(frame) {
                        self.incomplete.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }
}

fn read_trace(path: &Path) -> Result<(Replay, bool, bool)> {
    let mut reader = BufReader::new(File::open(path).map_err(|_| "cannot open trace")?);
    let mut archive = None;
    let mut bytes = Vec::new();
    let mut omitted = false;
    let mut gaps = false;
    let mut total = 0;
    loop {
        bytes.clear();
        let n = reader
            .by_ref()
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| "cannot read trace")?;
        if n == 0 {
            break;
        }
        total += n;
        if n > MAX_FRAME || total > ebo_runtime::program::execution::stream::MAX_BYTES {
            return Err("oversize trace".into());
        }
        if !bytes.ends_with(b"\n") {
            gaps = true;
            break;
        }
        let frame = Frame::parse(&bytes)?;
        omitted |= frame.omitted_tasks > 0 || frame.kind == Kind::Coverage;
        archive
            .get_or_insert_with(|| Replay::new(frame.identity))
            .apply(frame)?;
    }
    let archive = archive.ok_or("empty observation")?;
    Ok((archive, omitted, gaps))
}

pub fn canonical(path: &Path) -> Result<()> {
    use std::io::Write;
    let (archive, _, truncated) = read_trace(path)?;
    if truncated {
        return Err("partial final observation".into());
    }
    let mut out = std::io::stdout().lock();
    for frame in archive.frames() {
        out.write_all(&frame.line()?)
            .map_err(|_| "archive output closed")?;
    }
    Ok(())
}

pub fn replay(path: &Path) -> Result<Json> {
    let (archive, omitted, gaps) = read_trace(path)?;
    let tasks = archive.snapshot().collect::<Vec<_>>();
    let open = tasks.iter().any(|f| {
        if matches!(
            f.phase,
            Phase::CancelRequested | Phase::Acknowledged | Phase::Unconfirmed
        ) {
            return true;
        }
        matches!(
            f.phase,
            Phase::Started | Phase::Running | Phase::Queued | Phase::Discovered | Phase::Waiting
        )
    });
    let keys = tasks
        .iter()
        .map(|t| t.key)
        .collect::<std::collections::BTreeSet<_>>();
    let missing = tasks.iter().any(|f| {
        f.parent
            .iter()
            .chain(&f.dependencies)
            .chain(&f.retry_of)
            .chain(f.shared_work.iter())
            .any(|key| !keys.contains(key))
    });
    Ok(
        serde_json::json!({"incomplete":omitted||open||missing||gaps||archive.has_gaps(),"tasks":tasks}),
    )
}
