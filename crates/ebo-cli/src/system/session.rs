//! Checkpoints of paused programs, and threads that keep one paused.
use super::{err, list, record, text};
use crate::{
    app::Result,
    host::{Host, Reader},
};
use ebo_modules::{Profile, Program, Source};
use ebo_runtime::{
    neural::device::Device,
    program::{
        Value,
        session::{Accepted, Checkpoint, MAX_BYTES, Pause, Reply, Resident},
    },
};
use serde::{
    Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value as Json, json, value::RawValue};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{Builder, JoinHandle},
};

/// A program with everything it imports, read once. Threads that link it share
/// the model files. None of them reads an import.
pub struct Inputs {
    entry: Source,
    sources: BTreeMap<(String, String), Source>,
    pub files: Reader,
}

impl Inputs {
    pub fn open(path: &str, source: &str, locked: bool) -> Result<(Self, Program)> {
        let (mut host, mut entry) = Host::open(path, source, false)?;
        host.configure(&mut entry, Profile::Auto, locked)?;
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
        .map_err(err)?;
        host.verify_link(&program)?;
        let inputs = Self {
            entry,
            sources,
            files: host.reader(),
        };
        Ok((inputs, program))
    }

    fn link(&self) -> Result<Program> {
        Program::link(self.entry.clone(), |from, key| {
            let source = self.sources.get(&(from.into(), key.into()));
            source
                .cloned()
                .ok_or_else(|| "missing pinned program input".into())
        })
        .map_err(err)
    }
}

pub fn write(state: &Checkpoint) -> Result<String> {
    serde_json::to_string(state).map_err(err)
}

/// What a lane is asked to do with its session.
pub enum Order {
    Open(String, Option<Box<Checkpoint>>),
    Reply(String, Reply),
    Show,
    Save,
    Close,
}

struct Answer {
    body: Result<Json>,
    /// The session has ended.
    released: bool,
}

/// A thread that runs one session at a time. The evaluator stays paused in it
/// between replies, and model files stay loaded for the next session.
pub struct Lane {
    orders: Sender<Order>,
    answers: Receiver<Answer>,
    thread: JoinHandle<()>,
}

impl Lane {
    pub fn spawn(
        inputs: Arc<Inputs>,
        target: String,
        device: Device,
        cache: Option<usize>,
    ) -> Result<Self> {
        let (orders, inbox) = channel();
        let (outbox, answers) = channel();
        let (init, ready) = channel();
        let work = move || {
            let program = match inputs.link() {
                Ok(program) => program,
                Err(e) => return drop(init.send(Err(e))),
            };
            let runtime = match cache {
                Some(n) => Resident::with_model_cache_limit(&program, device, n),
                None => Resident::new(&program, device),
            };
            let runtime = match runtime {
                Ok(runtime) => runtime,
                Err(e) => return drop(init.send(Err(e))),
            };
            if init.send(Ok(())).is_err() {
                return;
            }
            let desk = Desk {
                orders: inbox,
                answers: outbox,
                runtime: &runtime,
            };
            while let Ok(Order::Open(session, restore)) = desk.orders.recv() {
                if desk
                    .session(&inputs, &target, &session, restore.map(|s| *s))
                    .is_err()
                {
                    break;
                }
            }
        };
        let thread = Builder::new()
            .name("ebo-resident".into())
            .stack_size(8 << 20)
            .spawn(work)
            .map_err(err)?;
        ready.recv().map_err(|_| "worker initialization failed")??;
        Ok(Self {
            orders,
            answers,
            thread,
        })
    }

    /// The fields of the answer as JSON texts, or the message of a failure.
    pub fn ask(&self, order: Order) -> Result<Value> {
        let sent = self.orders.send(order);
        sent.map_err(|_| "worker unavailable")?;
        let answer = self.answers.recv();
        let Answer { body, released } = answer.map_err(|_| "resident evaluator stopped")?;
        let (fields, failure) = match body {
            Ok(Json::Object(fields)) => {
                let fields = fields.into_iter().map(|(name, value)| {
                    record([("name", text(name)), ("value", text(value.to_string()))])
                });
                (list(fields), Value::Null)
            }
            Ok(_) => return Err("expected fields".into()),
            Err(e) => (list([].into_iter()), text(e)),
        };
        Ok(record([
            ("fields", fields),
            ("failure", failure),
            ("released", Value::Bool(released)),
        ]))
    }
}

#[derive(Default)]
pub struct Lanes(pub Vec<Lane>);

/// Disconnecting wakes each thread, which then unwinds its evaluator.
impl Drop for Lanes {
    fn drop(&mut self) {
        for lane in self.0.drain(..) {
            drop((lane.orders, lane.answers));
            let _ = lane.thread.join();
        }
    }
}

struct Desk<'a> {
    orders: Receiver<Order>,
    answers: Sender<Answer>,
    runtime: &'a Resident<'a>,
}

impl Desk<'_> {
    fn send(&self, body: Result<Json>, released: bool) -> Result<()> {
        let sent = self.answers.send(Answer { body, released });
        sent.map_err(|_| "resident host disconnected".into())
    }

    fn session(
        &self,
        inputs: &Inputs,
        target: &str,
        session: &str,
        restore: Option<Checkpoint>,
    ) -> Result<()> {
        let mut closed = false;
        let mut read = |from: &str, path: &str| inputs.files.graph(from, path);
        let outcome = self
            .runtime
            .run(&mut read, target, session, restore, |pause| {
                let next = self.paused(&pause)?;
                closed = next.is_none();
                next.ok_or_else(|| "session closed".into())
            });
        match outcome {
            _ if closed => (),
            Err(e) => return self.send(Err(e), true),
            Ok((state, work)) => {
                self.finished(&state, &work)?;
            }
        }
        self.send(Ok(json!({"state":"closed"})), true)
    }

    fn paused(&self, pause: &Pause<'_>) -> Result<Option<Accepted>> {
        let pending = pause.request();
        self.serve(
            || {
                json!({"state":"pending","pending":pending,"result":null,
                    "accepted":pending.ordinal,"work":pause.work()})
            },
            |reply, channel| pause.accept(reply, channel),
            || pause.checkpoint(),
        )
    }

    fn finished(&self, state: &Checkpoint, work: &Json) -> Result<Option<Accepted>> {
        self.serve(
            || {
                json!({"state":"done","pending":null,"result":state.result(),
                    "accepted":state.accepted(),"work":work})
            },
            |reply, channel| match state.duplicate(&reply, channel)? {
                true => Ok(None),
                false => Err("stale or unknown request identity".into()),
            },
            || Ok(state.clone()),
        )
    }

    /// Do orders until a reply continues the program, or give nothing when the
    /// session is closed.
    fn serve(
        &self,
        show: impl Fn() -> Json,
        accept: impl Fn(Reply, &str) -> Result<Option<Accepted>>,
        save: impl Fn() -> Result<Checkpoint>,
    ) -> Result<Option<Accepted>> {
        let show = || {
            let mut body = show();
            body["program"] = json!(self.runtime.program_id());
            body["profile"] = json!(self.runtime.profile());
            body["fallback"] = json!(self.runtime.fallback());
            Ok(body)
        };
        self.send(show(), false)?;
        loop {
            let order = self.orders.recv();
            let body = match order.map_err(|_| "resident host disconnected")? {
                Order::Reply(channel, reply) => match accept(reply, &channel) {
                    Ok(Some(accepted)) => return Ok(Some(accepted)),
                    Ok(None) => show(),
                    Err(e) => Err(e),
                },
                Order::Show => show(),
                Order::Save => save().and_then(|state| {
                    // A saved file and a live copy have the same limit.
                    if write(&state)?.len() + 1 > MAX_BYTES {
                        return Err("checkpoint exceeds 64 MiB".into());
                    }
                    Ok(json!({"checkpoint":state}))
                }),
                Order::Close => return Ok(None),
                Order::Open(..) => Err("session already open".into()),
            };
            self.send(body, false)?;
        }
    }
}

/// The members of a JSON object or array as the texts they were written in.
struct Parts(usize);

impl<'de> Visitor<'de> for Parts {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("an object"),
            most => write!(f, "an object or a list of at most {most}"),
        }
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut parts = vec![];
        while let Some(part) = seq.next_element::<&RawValue>()? {
            if parts.len() == self.0 {
                return Err(de::Error::invalid_length(self.0 + 1, &self));
            }
            parts.push(text(part.get()));
        }
        Ok(list(parts.into_iter()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let (mut parts, mut names) = (vec![], HashSet::new());
        while let Some((name, part)) = map.next_entry::<String, &RawValue>()? {
            let value = text(part.get());
            parts.push(record([("name", text(name.as_str())), ("value", value)]));
            if !names.insert(name.clone()) {
                return Err(de::Error::custom(format!("duplicate field `{name}`")));
            }
        }
        Ok(list(parts.into_iter()))
    }
}

pub fn parts(json: &str, most: usize) -> Result<Value> {
    let mut reader = serde_json::Deserializer::from_str(json);
    let parts = reader.deserialize_any(Parts(most)).map_err(err)?;
    reader.end().map_err(err)?;
    let object = Value::Bool(json.trim_start().starts_with('{'));
    Ok(record([("object", object), ("parts", parts)]))
}
