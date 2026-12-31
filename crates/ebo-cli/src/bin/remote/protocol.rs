//! Only commands and their checked receipts carry application values.
//! Observation accepts neither source text nor arbitrary diagnostic strings.
use super::*;
use std::io::{Read, Write};

pub const MAX_MESSAGE: usize = 2 << 20;
pub const PAGE: usize = 16;
pub const MAX_PAGE: usize = 256;
pub const MAX_ATTEMPTS: usize = 4;

/// Checkpoint high-water marks are inclusive, one-based attempt numbers.
pub type Issued = std::collections::BTreeMap<usize, usize>;

fn valid_attempt(task: usize, attempt: usize) -> bool {
    (1..=256).contains(&task) && (1..=MAX_ATTEMPTS).contains(&attempt)
}

pub fn valid_issued(issued: &Issued) -> bool {
    issued.len() <= 256
        && issued
            .iter()
            .all(|(&task, &attempt)| valid_attempt(task, attempt))
}

pub const MAX_JOBS: usize = 512;
pub const MAX_RUNNING: usize = 8;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Version {
    #[serde(rename = "ebo/remote/1")]
    V1,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Off,
    Lifecycle,
    Progress,
    Diagnostic,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    Function,
    Plan,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub milliseconds: u64,
    pub bytes: usize,
}

impl Budget {
    pub fn check(self) -> Result<()> {
        if !(1..=300_000).contains(&self.milliseconds)
            || !((8 << 20)..=(1024 << 20)).contains(&self.bytes)
        {
            return Err("budget out of range".into());
        }
        Ok(())
    }

    pub fn permits(self, other: Self) -> bool {
        other.check().is_ok()
            && other.bytes <= self.bytes
            && other.milliseconds <= self.milliseconds
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialOrd, Ord, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Id {
    pub run: [u8; 16],
    pub task: usize,
    pub attempt: usize,
}

impl Id {
    pub fn key(self) -> Key {
        // Leave 0..MAX_TASKS to the ordinary evaluator and parallel journal.
        Key::task(MAX_TASKS + self.task, self.attempt)
    }
    pub fn check(self) -> Result<()> {
        if !valid_attempt(self.task, self.attempt) {
            return Err("invalid task or attempt".into());
        }
        Ok(())
    }
}

/// The control plane identifies a frozen grant. The program, target and
/// deployment paths live exclusively in the two hosts' configurations.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub id: Id,
    pub identity: RunIdentity,
    pub boot: [u8; 16],
    pub mode: Mode,
    pub budget: Budget,
    pub args: Vec<Json>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub id: Id,
    pub boot: [u8; 16],
    pub worker: Producer,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello,
    Submit {
        job: Box<Assignment>,
    },
    Poll {
        ticket: Ticket,
    },
    Events {
        ticket: Ticket,
        after: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    Snapshot {
        ticket: Ticket,
    },
    Cancel {
        id: Id,
        boot: [u8; 16],
    },
    Release {
        ticket: Ticket,
    },
    /// Only the authenticated controller can reclaim orphaned terminal
    /// receipts. A delayed request must never touch a subsequent attempt.
    Reclaim {
        run: [u8; 16],
        boot: [u8; 16],
        through: Vec<(usize, usize)>,
    },
}

pub use ebo_runtime::program::execution::stream::Reason;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum State {
    Running,
    Stopping,
    Failed { reason: Reason },
    Complete { value: Json },
}

impl State {
    pub fn terminal(&self) -> bool {
        matches!(self, Self::Failed { .. } | Self::Complete { .. })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Hello {
        boot: [u8; 16],
        worker_id: usize,
        program: [u8; 32],
        runtime: [u8; 32],
        budget: Budget,
        diagnostic: bool,
        max_message: usize,
        entry: Entry,
    },
    Admitted {
        ticket: Ticket,
    },
    Status {
        ticket: Ticket,
        state: State,
        #[serde(skip_serializing_if = "Option::is_none")]
        launch_ns: Option<u64>,
        last: usize,
        incomplete: bool,
    },
    Page {
        ticket: Ticket,
        frames: Vec<Frame>,
        last: usize,
        incomplete: bool,
    },
    Snapshot {
        ticket: Ticket,
        frames: Vec<Frame>,
        through: usize,
        incomplete: bool,
    },
    Cancellation {
        id: Id,
        stopped: bool,
    },
    Released,
    Reclaimed {
        released: usize,
    },
    Rejected {
        reason: Reason,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope<T> {
    pub version: Version,
    pub message: T,
}

pub fn send<W: Write, T: Serialize>(mut writer: W, message: &T) -> Result<()> {
    let bytes = serde_json::to_vec(&Envelope {
        version: Version::V1,
        message,
    })
    .map_err(|_| "cannot encode message")?;
    if bytes.len() > MAX_MESSAGE {
        return Err("oversize message".into());
    }
    writer
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .and_then(|_| writer.write_all(&bytes))
        .and_then(|_| writer.flush())
        .map_err(|_| "message write failed".into())
}

pub fn receive<R: Read, T: serde::de::DeserializeOwned>(mut reader: R) -> Result<T> {
    let mut header = [0; 4];
    reader
        .read_exact(&mut header)
        .map_err(|_| "message read failed")?;
    let n = u32::from_be_bytes(header) as usize;
    if !(1..=MAX_MESSAGE).contains(&n) {
        return Err("invalid frame length".into());
    }
    let mut bytes = vec![0; n];
    reader
        .read_exact(&mut bytes)
        .map_err(|_| "truncated message")?;
    let env: Envelope<T> =
        serde_json::from_slice(&bytes).map_err(|_| "invalid message or version")?;
    Ok(env.message)
}
