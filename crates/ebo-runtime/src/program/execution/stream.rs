//! A bounded, payload-free wire projection of the execution journal.
//!
//! Sequences belong to one producer lifetime. Child clocks measure local
//! durations only. A coordinator receipt, never a child completion, accepts
//! work. Replay has no access to the executable, grants or input values.
use super::{Detail, Event, Kind, Occurrence, Phase, RunIdentity, Work, WorkUnit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_RECORDS: usize = 32_768;
pub const MAX_PRODUCERS: usize = 1_024;
pub const MAX_FRAME: usize = 64 * 1024;
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Version {
    #[serde(rename = "ebo/observation/1")]
    V1,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Producer {
    pub worker_id: Option<usize>,
    pub worker_epoch: u64,
}

impl Producer {
    pub const COORDINATOR: Self = Self {
        worker_id: None,
        worker_epoch: 0,
    };

    pub fn worker(id: usize, epoch: u64) -> Self {
        Self {
            worker_id: Some(id),
            worker_epoch: epoch,
        }
    }
}

/// The scheduling key is stable across retries. Scope worker-local spans
/// by the producer as well, even if two workers both start their journal at 0.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub task_id: usize,
    pub attempt_id: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<(Producer, usize)>,
}

impl Key {
    pub fn task(task_id: usize, attempt_id: usize) -> Self {
        Self {
            task_id,
            attempt_id,
            span: None,
        }
    }

    pub fn child(self, producer: Producer, local: usize) -> Self {
        Self {
            span: Some((producer, local)),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Cpu,
    Metal,
    Cranelift,
    RemoteCpu,
    Compact,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "certainty", rename_all = "snake_case", deny_unknown_fields)]
pub enum Progress {
    Unknown,
    Exact {
        unit: WorkUnit,
        accepted: usize,
        total: usize,
    },
    Estimated {
        unit: WorkUnit,
        lower: usize,
        upper: usize,
    },
}

impl From<Work> for Progress {
    fn from(work: Work) -> Self {
        match work {
            Work::Exact {
                unit,
                accepted,
                total,
            } => Self::Exact {
                unit,
                accepted,
                total,
            },
            Work::Estimated {
                unit, lower, upper, ..
            } => Self::Estimated { unit, lower, upper },
            Work::Unknown => Self::Unknown,
        }
    }
}

/// A closed set of failure categories. Raw worker errors are never telemetry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Evaluation,
    Budget,
    Lost,
    Cancelled,
    Incompatible,
    Unauthorized,
    Capacity,
    Conflict,
    Invalid,
    Stale,
}

/// Bounds on a producer's monotonic origin, relative to the coordinator
/// clock. Derive these from causality, without reading a remote wall clock.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Alignment {
    pub lower_ns: u64,
    pub upper_ns: u64,
}

impl Alignment {
    /// The child cannot start before dispatch, or produce its first event
    /// after the collector receives it. Do not infer one-way transit time.
    pub fn bracket(dispatch_ns: u64, receive_ns: u64) -> Option<Self> {
        (dispatch_ns <= receive_ns).then_some(Self {
            lower_ns: dispatch_ns,
            upper_ns: receive_ns,
        })
    }
}

/// No free-form payloads, filenames, symbols, raw errors or network addresses.
/// The host supplies opaque input and run IDs, never a digest of a small secret.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub version: Version,
    pub identity: RunIdentity,
    pub producer: Producer,
    /// The coordinator can identify an admitted worker before its first
    /// event reaches the collector. Admission is not proof of execution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assigned: Option<Producer>,
    pub sequence: usize,
    pub key: Key,
    pub parent: Option<Key>,
    pub kind: Kind,
    pub phase: Phase,
    pub elapsed_ns: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<Alignment>,
    /// Supervisor-local time from admitting the attempt to starting its child.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_ns: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    pub work: Progress,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Key>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retry_of: Vec<Key>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_work: Option<Key>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<Occurrence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Box<Detail>>,
    pub omitted_tasks: usize,
}

impl Frame {
    pub fn new(
        identity: RunIdentity,
        producer: Producer,
        sequence: usize,
        key: Key,
        kind: Kind,
        phase: Phase,
        elapsed_ns: u64,
    ) -> Self {
        Self {
            version: Version::V1,
            identity,
            producer,
            assigned: None,
            sequence,
            key,
            kind,
            phase,
            elapsed_ns,
            alignment: None,
            launch_ns: None,
            reason: None,
            parent: None,
            dependencies: vec![],
            retry_of: vec![],
            shared_work: None,
            work: Progress::Unknown,
            occurrence: None,
            backend: None,
            detail: None,
            omitted_tasks: 0,
        }
    }

    /// Project a local execution. A remote invocation's top-level span is a
    /// child of the assigned task. Keep all nested edges in the same attempt.
    pub fn local(
        identity: RunIdentity,
        event: &Event,
        assignment: Option<(Producer, Key)>,
    ) -> Self {
        let producer = assignment.map_or(Producer::COORDINATOR, |(worker, _)| worker);
        let key = |id| assignment.map_or(Key::task(id, 1), |(p, task)| task.child(p, id));
        let mut frame = Self::new(
            identity,
            producer,
            event.sequence,
            key(event.task),
            event.kind,
            event.phase,
            event.elapsed_ns.try_into().unwrap_or(u64::MAX),
        );
        frame.parent = event
            .parent
            .map(key)
            .or_else(|| assignment.map(|(_, task)| task));
        frame.dependencies = event.dependencies.iter().copied().map(key).collect();
        frame.shared_work = event.shared_work.map(key);
        frame.work = event.work.into();
        frame.occurrence = event.occurrence;
        frame.backend = match event.backend {
            Some("remote_cpu") => Some(Backend::RemoteCpu),
            Some("compact") => Some(Backend::Compact),
            Some("cpu") => Some(Backend::Cpu),
            Some("metal") => Some(Backend::Metal),
            Some("cranelift") => Some(Backend::Cranelift),
            _ => None,
        };
        frame.detail = event.detail.clone();
        frame.omitted_tasks = event.omitted_tasks;
        frame
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if (self.phase == Phase::Accepted
            && !matches!(
                self.kind,
                Kind::Remote | Kind::ShardRequest | Kind::Edit | Kind::Acknowledgement
            ))
            || (self.phase == Phase::Replayed
                && !matches!(self.kind, Kind::Remote | Kind::ShardRequest))
        {
            return Err("invalid receipt kind");
        }
        if self.reason.is_some()
            && !matches!(self.phase, Phase::Lost | Phase::Failed | Phase::Cancelled)
        {
            return Err("unexpected failure reason");
        }
        if let Some(worker) = self.assigned
            && (self.producer.worker_id.is_some()
                || self.kind != Kind::Remote
                || self.phase != Phase::Waiting
                || worker.worker_id.is_none()
                || worker.worker_epoch == 0)
        {
            return Err("invalid remote assignment");
        }
        if self.launch_ns.is_some()
            && (self.kind != Kind::Receipt || self.producer.worker_id.is_some())
        {
            return Err("unexpected supervisor duration");
        }
        if self
            .alignment
            .is_some_and(|w| w.lower_ns > w.upper_ns || self.producer.worker_id.is_none())
        {
            return Err("invalid clock interval");
        }
        if self.sequence == 0
            || self.key.attempt_id == 0
            || self.dependencies.len() > 256
            || self.retry_of.len() > 8
            || self.parent == Some(self.key)
            || self.shared_work == Some(self.key)
            || self.dependencies.contains(&self.key)
            || self.retry_of.contains(&self.key)
            || self.occurrence.is_some_and(|site| site.start > site.end)
            || self
                .parent
                .iter()
                .chain(&self.dependencies)
                .chain(&self.retry_of)
                .chain(self.shared_work.iter())
                .any(|key| key.attempt_id == 0)
            || self
                .retry_of
                .iter()
                .any(|key| key.attempt_id >= self.key.attempt_id)
        {
            return Err("invalid observation identity or edge");
        }
        if let Some(Detail::Shard {
            reads,
            retry_of,
            attempt,
            ..
        }) = self.detail.as_deref()
        {
            if self.kind != Kind::ShardRequest
                || *attempt != self.key.attempt_id
                || reads.is_empty()
                || reads.len() > 8
                || reads[0] == 0
                || reads.last().is_some_and(|&last| last > 8)
                || reads.windows(2).any(|pair| pair[0] >= pair[1])
                || retry_of.len() > 8
            {
                return Err("invalid shard attribution");
            }
        }
        match (self.producer.worker_id, self.key.span) {
            (None, None) => {}
            (Some(_), Some((owner, _))) if owner == self.producer && owner.worker_epoch != 0 => {
                if self.parent.is_none()
                    || matches!(self.phase, Phase::Accepted | Phase::Replayed)
                    || matches!(self.detail.as_deref(), Some(Detail::Shard { .. }))
                    || !self.retry_of.is_empty()
                    || self
                        .parent
                        .iter()
                        .chain(self.dependencies.iter())
                        .chain(self.shared_work.iter())
                        .any(|k| {
                            k.task_id != self.key.task_id
                                || k.attempt_id != self.key.attempt_id
                                || k.span.is_some_and(|(p, _)| p != owner)
                        })
                {
                    return Err("worker observation escaped its assignment");
                }
            }
            _ => return Err("producer does not own span"),
        }
        match self.work {
            Progress::Exact {
                accepted, total, ..
            } if accepted > total => Err("invalid exact progress"),
            Progress::Estimated { lower, upper, .. } if lower > upper => Err("invalid estimate"),
            _ => Ok(()),
        }
    }

    pub fn line(&self) -> Result<Vec<u8>, &'static str> {
        self.validate()?;
        let mut bytes = serde_json::to_vec(self).map_err(|_| "invalid observation")?;
        bytes.push(b'\n');
        if bytes.len() > MAX_FRAME {
            return Err("oversize observation");
        }
        Ok(bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_FRAME || bytes.last() != Some(&b'\n') {
            return Err("truncated or oversized observation");
        }
        let frame: Self = serde_json::from_slice(bytes).map_err(|_| "invalid observation frame")?;
        frame.validate()?;
        Ok(frame)
    }
}

/// Maps the coordinator's journal-local IDs to logical operation IDs.
/// A split or merged retry is a new group with explicit predecessor edges.
/// An exact retry reuses the logical ID and advances the attempt.
#[derive(Default)]
pub struct Shards {
    tasks: BTreeMap<usize, (Key, Vec<usize>)>,
}

impl Shards {
    pub fn project(&mut self, identity: RunIdentity, event: &Event) -> Frame {
        let mut frame = Frame::local(identity, event, None);
        if let Some(Detail::Shard {
            attempt,
            retry_of,
            reads,
            ..
        }) = event.detail.as_deref()
        {
            let previous: Vec<_> = retry_of
                .iter()
                .filter_map(|id| self.tasks.get(id))
                .collect();
            let logical = match previous.as_slice() {
                [prior] if prior.1 == *reads => prior.0.task_id,
                _ => event.task,
            };
            frame.retry_of = previous.into_iter().map(|(key, _)| *key).collect();
            frame.key = Key::task(logical, *attempt);
            self.tasks.insert(event.task, (frame.key, reads.clone()));
        }
        frame
    }
}

/// One bounded run. The contiguous high-water mark never crosses a gap.
/// Retain the frames for conflict checks and exact per-producer reconnect.
pub struct Replay {
    identity: RunIdentity,
    records: BTreeMap<(Producer, usize), Frame>,
    cursors: BTreeMap<Producer, usize>,
    latest: BTreeMap<Key, (Producer, usize)>,
    // Re-delivery and later coordinator epochs may restate one verified
    // receipt. Two different winning attempts are never the same outcome.
    winners: BTreeMap<usize, Key>,
    bytes: usize,
}

impl Replay {
    pub fn new(identity: RunIdentity) -> Self {
        Self {
            identity,
            records: BTreeMap::new(),
            cursors: BTreeMap::new(),
            latest: BTreeMap::new(),
            winners: BTreeMap::new(),
            bytes: 0,
        }
    }

    pub fn cursor(&self, producer: Producer) -> usize {
        self.cursors.get(&producer).copied().unwrap_or_default()
    }

    /// A stable order for archiving a run. This is not wall-clock ordering.
    pub fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.records.values()
    }

    pub fn snapshot(&self) -> impl Iterator<Item = &Frame> {
        self.latest.values().map(|id| &self.records[id])
    }

    pub fn after(&self, producer: Producer, sequence: usize) -> impl Iterator<Item = &Frame> {
        use std::ops::Bound::{Excluded, Included};
        self.records
            .range((
                Excluded((producer, sequence)),
                Included((producer, usize::MAX)),
            ))
            .map(|(_, frame)| frame)
    }

    pub fn has_gaps(&self) -> bool {
        self.cursors.values().sum::<usize>() != self.records.len()
    }

    pub fn apply(&mut self, frame: Frame) -> Result<bool, &'static str> {
        if frame.identity != self.identity {
            return Err("foreign observation run");
        }
        let id = (frame.producer, frame.sequence);
        if let Some(old) = self.records.get(&id) {
            return if old == &frame {
                Ok(false)
            } else {
                Err("conflicting observation")
            };
        }
        let size = frame.line()?.len();
        if self.records.len() >= MAX_RECORDS
            || self.bytes + size > MAX_BYTES
            || (!self.cursors.contains_key(&frame.producer) && self.cursors.len() >= MAX_PRODUCERS)
        {
            return Err("observation retention limit reached");
        }
        if frame.kind == Kind::Remote && matches!(frame.phase, Phase::Accepted | Phase::Replayed) {
            let winner = self.winners.entry(frame.key.task_id).or_insert(frame.key);
            if *winner != frame.key {
                return Err("conflicting accepted attempts");
            }
        }
        self.bytes += size;
        let latest = self.latest.entry(frame.key).or_insert(id);
        if (latest.0.worker_epoch, latest.1) < (frame.producer.worker_epoch, frame.sequence) {
            *latest = id;
        }
        self.records.insert(id, frame);
        let cursor = self.cursors.entry(id.0).or_default();
        while self.records.contains_key(&(id.0, *cursor + 1)) {
            *cursor += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
