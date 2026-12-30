//! The parent assigns IDs. A child can only report one of three phases for
//! a dispatched command. We deliberately discard all other stderr content.
use crate::observe::{self, Output};
use ebo_runtime::{
    distributed::Command,
    program::execution::{
        Detail, Execution, Kind, Phase, RunIdentity,
        stream::{Frame, Key, Producer, Shards},
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const WORKER_FLAG: &str = "EBO_CLUSTER_OBSERVE_V1";
const PREFIX: &[u8] = b"ebo/worker/1 ";
const LIMIT: u64 = 4096;

pub struct CoordinatorTrace {
    pub journal: Execution,
    id: RunIdentity,
    cursor: usize,
    projection: Shards,
    output: Output,
    requests: BTreeMap<(usize, usize, usize), Key>,
}

impl CoordinatorTrace {
    pub fn new(plan_id: &str, output: Output) -> Result<Self, String> {
        let id = observe::identity(Sha256::digest(plan_id.as_bytes()).into())?;
        Ok(Self {
            journal: Execution::pinned(id),
            id,
            cursor: 0,
            output,
            projection: Shards::default(),
            requests: BTreeMap::new(),
        })
    }

    pub fn flush(&mut self) {
        for event in self.journal.read(self.cursor, Duration::ZERO).events {
            self.cursor = event.sequence;
            let frame = self.projection.project(self.id, &event);
            if frame.phase == Phase::Waiting
                && let Some(Detail::Shard {
                    round,
                    site,
                    attempt,
                    replayed: false,
                    ..
                }) = frame.detail.as_deref()
            {
                self.requests.insert((*site, *round, *attempt), frame.key);
            }
            self.output.emit(frame);
        }
    }

    pub fn peer(&self, epoch: u64) -> PeerTrace {
        PeerTrace {
            id: self.id,
            output: self.output.clone(),
            epoch,
            sent: Default::default(),
        }
    }

    pub fn request(&self, cmd: &Command) -> Option<Key> {
        self.requests
            .get(&(cmd.site, cmd.round, cmd.attempt))
            .copied()
    }
}

impl Drop for CoordinatorTrace {
    fn drop(&mut self) {
        self.flush();
    }
}

#[derive(Clone)]
pub struct PeerTrace {
    id: RunIdentity,
    output: Output,
    epoch: u64,
    sent: Arc<Mutex<BTreeMap<(usize, usize, usize), Key>>>,
}

impl PeerTrace {
    pub fn bind(&self, cmd: &Command, key: Key) {
        self.sent
            .lock()
            .unwrap()
            .insert((cmd.site, cmd.round, cmd.attempt), key);
    }

    pub fn drain(self, pipe: impl Read) {
        let mut input = BufReader::new(pipe);
        let mut line = Vec::new();
        let mut sequence = 0;
        let mut active = None;
        // A shard processes at most 16 requests. Only wait on the dedicated
        // reader thread. Never route a pulse through the fragment parser.
        loop {
            line.clear();
            let Ok(n) = input.by_ref().take(LIMIT + 1).read_until(b'\n', &mut line) else {
                break;
            };
            if n == 0 {
                break;
            }
            if n as u64 > LIMIT || !line.ends_with(b"\n") || sequence >= 32 {
                continue;
            }
            let Some(bytes) = line.strip_prefix(PREFIX) else {
                continue;
            };
            let Ok(pulse) = serde_json::from_slice::<Pulse>(bytes) else {
                continue;
            };
            let coord = (pulse.site, pulse.round, pulse.attempt);
            let Some(key) = self.sent.lock().unwrap().get(&coord).copied() else {
                continue;
            };
            match pulse.phase {
                Phase::Started if active.is_none() => active = Some(coord),
                Phase::Completed | Phase::Failed if active == Some(coord) => {
                    active = None;
                    self.sent.lock().unwrap().remove(&coord);
                }
                _ => continue,
            }
            sequence += 1;
            let producer = Producer::worker(pulse.site, self.epoch);
            let mut frame = Frame::new(
                self.id,
                producer,
                sequence,
                key.child(producer, 0),
                Kind::ShardWorker,
                pulse.phase,
                pulse.elapsed_ns,
            );
            frame.parent = Some(key);
            self.output.emit(frame);
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pulse {
    site: usize,
    round: usize,
    attempt: usize,
    phase: Phase,
    elapsed_ns: u64,
}

pub struct WorkerClock(Instant);

impl WorkerClock {
    pub fn start() -> Self {
        Self(Instant::now())
    }

    fn emit(&self, req: &Command, phase: Phase) {
        let pulse = Pulse {
            site: req.site,
            round: req.round,
            attempt: req.attempt,
            phase,
            elapsed_ns: self.0.elapsed().as_nanos().try_into().unwrap_or(u64::MAX),
        };
        let mut bytes = PREFIX.to_vec();
        if serde_json::to_writer(&mut bytes, &pulse).is_ok() && bytes.len() < LIMIT as usize {
            bytes.push(b'\n');
            let _ = std::io::stderr().lock().write_all(&bytes);
        }
    }

    pub fn answer<T, E>(&self, req: &Command, run: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.emit(req, Phase::Started);
        let result = run();
        self.emit(
            req,
            if result.is_ok() {
                Phase::Completed
            } else {
                Phase::Failed
            },
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebo_runtime::distributed::Shard;
    use std::{
        io::BufRead,
        process::{Command as Child, Stdio},
        sync::mpsc,
        thread,
    };

    // Spawn the same test binary. The worker performs a real projection but
    // cannot return a fragment until the parent has received the start.
    #[test]
    fn blocked_worker() {
        if std::env::var_os("EBO_TEST_CHILD").is_none() {
            return;
        }
        let cmd = request();
        let shard = Shard {
            deployment: cmd.deployment.clone(),
            revision: cmd.revision.clone(),
            site: cmd.site,
            mask: 1,
            values: 1,
        };
        let reply = WorkerClock::start()
            .answer(&cmd, || {
                let mut gate = String::new();
                std::io::stdin().read_line(&mut gate).unwrap();
                assert_eq!(gate, "release\n");
                shard.respond(&cmd)
            })
            .unwrap();
        assert_eq!(reply.values, 1);
    }

    fn request() -> Command {
        Command {
            deployment: "a".repeat(64),
            revision: "b".repeat(64),
            site: 2,
            round: 1,
            attempt: 1,
            mask: 1,
        }
    }

    fn gate(disconnect: bool) {
        let mut child = Child::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "system::cluster::observation::tests::blocked_worker",
                "--nocapture",
            ])
            .env("EBO_TEST_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let drain = thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let line = line.unwrap();
                if let Some(bytes) = line.as_bytes().strip_prefix(PREFIX) {
                    let phase = serde_json::from_slice::<Pulse>(bytes).unwrap().phase;
                    let _ = tx.send(phase);
                    if disconnect {
                        break;
                    }
                }
            }
        });
        let started = rx.recv_timeout(Duration::from_secs(10));
        let alive = child.try_wait().unwrap().is_none();
        if disconnect {
            // Drop the pipe while the worker is still blocked.
            assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
        }
        let release = child.stdin.take().unwrap().write_all(b"release\n");
        let finished = rx.recv_timeout(Duration::from_secs(10));
        if !disconnect && finished.is_err() {
            let _ = child.kill();
        }
        let ok = child.wait().unwrap().success();
        drain.join().unwrap();
        assert_eq!(started, Ok(Phase::Started));
        assert!(alive && release.is_ok() && ok);
        if disconnect {
            assert_eq!(finished, Err(mpsc::RecvTimeoutError::Disconnected));
        } else {
            assert_eq!(finished, Ok(Phase::Completed));
        }
    }

    #[test]
    fn pulse_is_observable_before_the_child_can_reply() {
        gate(false);
    }

    #[test]
    fn disconnect_before_release_does_not_change_the_fragment() {
        gate(true);
    }
}
