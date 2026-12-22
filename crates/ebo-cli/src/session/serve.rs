//! One local JSON stream. Each live trajectory owns a parked evaluator
//! stack. Idle workers reuse immutable model handles for the next session.
mod worker;
use crate::host::Host;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    neural::device::Device,
    program::session::{Checkpoint, MAX_BYTES},
};
use serde::{
    Deserialize, Deserializer,
    de::{self, SeqAccess, Visitor},
};
use serde_json::{Value as Json, json, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Read, Write},
    sync::Arc,
};

type Result<T> = std::result::Result<T, String>;
const MAX_BATCH: usize = 256;
// A compact restore frame must fit a maximum-size checkpoint plus its
// command wrapper and the escaped session identifier (up to 256 bytes).
const MAX_FRAME: usize = MAX_BYTES + 4096;

// Bound the command index before allocating it. Parse the whole outer
// frame before any dispatch, then validate each object independently.
struct Batch<'a>(Vec<&'a RawValue>);
impl<'de> Deserialize<'de> for Batch<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Bounded;
        impl<'de> Visitor<'de> for Bounded {
            type Value = Batch<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("1 to 256 commands in a batch")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(item) = seq.next_element()? {
                    if entries.len() >= MAX_BATCH {
                        return Err(de::Error::invalid_length(MAX_BATCH + 1, &self));
                    }
                    entries.push(item);
                }
                if entries.is_empty() {
                    return Err(de::Error::invalid_length(0, &self));
                }
                Ok(Batch(entries))
            }
        }
        d.deserialize_seq(Bounded)
    }
}

// Capturing the link once shares SafeTensors snapshots across workers.
// Rowan syntax nodes stay local to their worker. No worker reads imports.
struct Inputs {
    entry: Source,
    sources: BTreeMap<(String, String), Source>,
    host: Host,
    target: String,
    device: Device,
    cache_limit: Option<usize>,
    permits: BTreeSet<String>,
}
impl Inputs {
    fn link(&self) -> Result<Program> {
        Program::link(self.entry.clone(), |from, key| {
            self.sources
                .get(&(from.into(), key.into()))
                .cloned()
                .ok_or_else(|| "missing pinned program input".into())
        })
        .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Start {
        session: String,
    },
    Restore {
        session: String,
        checkpoint: Box<Checkpoint>,
    },
    Reply {
        session: String,
        channel: String,
        id: String,
        value: Json,
    },
    Inspect {
        session: String,
    },
    Checkpoint {
        session: String,
    },
    Close {
        session: String,
    },
}
impl Command {
    fn session(&self) -> &str {
        match self {
            Self::Start { session }
            | Self::Restore { session, .. }
            | Self::Reply { session, .. }
            | Self::Inspect { session }
            | Self::Checkpoint { session }
            | Self::Close { session } => session,
        }
    }
    fn opening(&self) -> bool {
        matches!(self, Self::Start { .. } | Self::Restore { .. })
    }
}

struct Server {
    inputs: Arc<Inputs>,
    lanes: Vec<worker::Lane>,
    sessions: BTreeMap<String, usize>,
    capacity: usize,
}
impl Server {
    fn dispatch(&mut self, command: Command) -> Result<Json> {
        let session = command.session().to_string();
        let index = if command.opening() {
            if self.sessions.contains_key(&session) {
                return Err("session is already open".into());
            }
            let free = (0..self.lanes.len()).find(|i| !self.sessions.values().any(|v| v == i));
            if let Some(slot) = free {
                slot
            } else {
                if self.lanes.len() >= self.capacity {
                    return Err("session capacity reached. Close a session first".into());
                }
                self.lanes.push(worker::Lane::spawn(self.inputs.clone())?);
                self.lanes.len() - 1
            }
        } else {
            *self.sessions.get(&session).ok_or("unknown session")?
        };
        if let Command::Reply { channel, .. } = &command
            && !self.inputs.permits.contains(channel)
        {
            return Err("channel denied by resident host".into());
        }
        let response = self.lanes[index].exchange(command)?;
        if response.released {
            self.sessions.remove(&session);
        } else {
            self.sessions.insert(session.clone(), index);
        }
        let mut message = response.body?;
        message["ok"] = json!(true);
        message["session"] = json!(session);
        message["worker"] = json!(index);
        Ok(message)
    }

    fn message(&mut self, raw: &[u8]) -> Json {
        let command: Command = match serde_json::from_slice(raw) {
            Ok(v) => v,
            Err(e) => return error(e),
        };
        let id = command.session().to_owned();
        match self.dispatch(command) {
            Ok(body) => body,
            Err(message) => json!({"ok":false,"session":id,"error":message}),
        }
    }

    fn frame(&mut self, line: &[u8], out: &mut impl Write) -> io::Result<()> {
        if line.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
            let entries = match serde_json::from_slice::<Batch>(line) {
                Ok(Batch(xs)) => xs,
                Err(e) => return write!(out, "{}", error(e)),
            };
            write!(out, "[")?;
            for (i, entry) in entries.iter().enumerate() {
                if i != 0 {
                    write!(out, ",")?;
                }
                write!(out, "{}", self.message(entry.get().as_bytes()))?;
            }
            write!(out, "]")
        } else {
            write!(out, "{}", self.message(line))
        }
    }
    fn serve(&mut self, mut input: impl BufRead, mut out: impl Write) -> io::Result<()> {
        let mut line = vec![];
        loop {
            line.clear();
            let n = input
                .by_ref()
                .take(MAX_FRAME as u64 + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(());
            }
            if n > MAX_FRAME {
                if !line.ends_with(b"\n") {
                    input.skip_until(b'\n')?;
                }
                write!(
                    out,
                    "{}",
                    error("session command exceeds 64 MiB plus 4 KiB framing")
                )?;
            } else {
                self.frame(&line, &mut out)?;
            }
            writeln!(out)?;
            out.flush()?;
        }
    }
}

fn error(e: impl ToString) -> Json {
    json!({"ok":false,"error":e.to_string()})
}

pub(super) fn run(path: &str, target: &str, flags: &[String], locked: bool) -> Result<bool> {
    let mut permits = BTreeSet::new();
    let mut device = None;
    let mut capacity = None;
    let mut cache_limit = None;
    let mut args = flags.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(crate::USAGE)?;
        match flag.as_str() {
            "--permit" if !value.trim().is_empty() && value.len() <= 256 => {
                permits.insert(value.clone());
            }
            "--device" if device.is_none() => device = Some(crate::modules::device(value)?),
            "--model-cache-mib" if cache_limit.is_none() => {
                cache_limit = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .and_then(|v| v.checked_mul(1 << 20))
                        .ok_or("expected a nonnegative, addressable model cache size in MiB")?,
                );
            }
            "--capacity" if capacity.is_none() => {
                capacity = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|v| (1..=16).contains(v))
                        .ok_or("expected capacity from 1 to 16")?,
                )
            }
            _ => return Err(crate::USAGE.into()),
        }
    }
    let text = String::from_utf8(super::read(path)?).map_err(|e| e.to_string())?;
    let (mut host, mut entry) = Host::open(path, &text, false)?;
    host.configure(&mut entry, ebo_modules::Profile::Auto, locked)?;
    let mut sources = BTreeMap::new();
    let program = Program::link(entry.clone(), |from, key| {
        let id = (from.into(), key.into());
        if let Some(source) = sources.get(&id) {
            return Ok(Source::clone(source));
        }
        let source = host.import(from, key)?;
        sources.insert(id, source.clone());
        Ok(source)
    })
    .map_err(|e| e.to_string())?;
    host.verify_link(&program)?;
    drop(program);
    let inputs = Arc::new(Inputs {
        host,
        entry,
        sources,
        permits,
        device: device.unwrap_or_default(),
        cache_limit,
        target: target.into(),
    });
    let mut server = Server {
        inputs,
        lanes: vec![],
        sessions: BTreeMap::new(),
        capacity: capacity.unwrap_or(4),
    };
    match server.serve(io::stdin().lock(), io::stdout().lock()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(true),
        Err(e) => Err(e.to_string()),
    }
}
