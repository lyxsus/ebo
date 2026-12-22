//! The command stream is serialized. A worker only runs while answering
//! one message. Disconnect wakes blocked receives and unwinds the stack.
use super::{Arc, Command, Inputs, Json, Result, json};
use ebo_runtime::program::session::{Accepted, Checkpoint, Pause, Reply, Resident};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

pub(super) struct Response {
    pub(super) body: Result<Json>,
    pub(super) released: bool,
}

pub(super) struct Lane {
    send: Option<Sender<Command>>,
    recv: Receiver<Response>,
    join: Option<JoinHandle<()>>,
}
impl Lane {
    pub(super) fn spawn(inputs: Arc<Inputs>) -> Result<Self> {
        let (send, commands) = mpsc::channel();
        let (replies, recv) = mpsc::channel();
        let (init, ready) = mpsc::channel();
        let join = thread::Builder::new()
            .name("ebo-resident".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let program = match inputs.link() {
                    Ok(program) => program,
                    Err(e) => {
                        let _ = init.send(Err(e));
                        return;
                    }
                };
                let configured = match inputs.cache_limit {
                    Some(n) => Resident::with_model_cache_limit(&program, inputs.device, n),
                    None => Resident::new(&program, inputs.device),
                };
                let runtime = match configured {
                    Ok(runtime) => runtime,
                    Err(e) => {
                        let _ = init.send(Err(e));
                        return;
                    }
                };
                if init.send(Ok(())).is_err() {
                    return;
                }
                let worker = Worker { commands, replies };
                while let Ok(first) = worker.commands.recv() {
                    let session = first.session().to_owned();
                    let restore = match first {
                        Command::Start { .. } => None,
                        Command::Restore { checkpoint, .. } => Some(*checkpoint),
                        _ => break,
                    };
                    let mut closed = false;
                    let mut read = |from: &str, path: &str| inputs.host.graph(from, path);
                    let outcome =
                        runtime.run(&mut read, &inputs.target, &session, restore, |pause| {
                            worker.pause(&runtime, pause, &mut closed)
                        });
                    let sent = if closed {
                        worker.close()
                    } else {
                        match outcome {
                            Err(e) => worker.send(Err(e), true),
                            Ok((state, work)) => worker.finished(&runtime, state, work),
                        }
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let lane = Self {
            send: Some(send),
            recv,
            join: Some(join),
        };
        ready.recv().map_err(|_| "worker initialization failed")??;
        Ok(lane)
    }
    pub(super) fn exchange(&self, command: Command) -> Result<Response> {
        self.send
            .as_ref()
            .unwrap()
            .send(command)
            .map_err(|_| "worker unavailable")?;
        self.recv
            .recv()
            .map_err(|_| "resident evaluator stopped".into())
    }
}
impl Drop for Lane {
    fn drop(&mut self) {
        drop(self.send.take());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn checkpoint(state: &Checkpoint) -> Result<Json> {
    // Cold files and live snapshots have the same portability limit.
    if serde_json::to_vec(state).map_err(|e| e.to_string())?.len() + 1 > super::MAX_BYTES {
        return Err("checkpoint exceeds 64 MiB".into());
    }
    Ok(json!({"checkpoint":state}))
}

struct Worker {
    commands: Receiver<Command>,
    replies: Sender<Response>,
}
impl Worker {
    fn send(&self, body: Result<Json>, released: bool) -> Result<()> {
        self.replies
            .send(Response { body, released })
            .map_err(|_| "resident host disconnected".into())
    }
    fn close(&self) -> Result<()> {
        self.send(Ok(json!({"state":"closed"})), true)
    }
    fn next(&self) -> Result<Command> {
        self.commands
            .recv()
            .map_err(|_| "resident host disconnected".into())
    }
    fn pause(
        &self,
        runtime: &Resident<'_>,
        pause: Pause<'_>,
        closed: &mut bool,
    ) -> Result<Accepted> {
        let status = || {
            Ok(
                json!({"state":"pending","pending":pause.request(),"result":null,
            "program":runtime.program_id(),"profile":runtime.profile(),"fallback":runtime.fallback(),
            "accepted":pause.request().ordinal,"work":pause.work()}),
            )
        };
        self.send(status(), false)?;
        loop {
            let body = match self.next()? {
                Command::Reply {
                    channel, id, value, ..
                } => match pause.accept(Reply { id, value }, &channel) {
                    Ok(Some(accepted)) => return Ok(accepted),
                    Ok(None) => status(),
                    Err(e) => Err(e),
                },
                Command::Inspect { .. } => status(),
                Command::Checkpoint { .. } => pause.checkpoint().and_then(|cp| checkpoint(&cp)),
                Command::Close { .. } => {
                    *closed = true;
                    return Err("session closed".into());
                }
                _ => Err("session already open".into()),
            };
            self.send(body, false)?;
        }
    }
    fn finished(&self, runtime: &Resident<'_>, state: Checkpoint, work: Json) -> Result<()> {
        let status = || {
            Ok(
                json!({"state":"done","pending":null,"result":state.result(),
            "program":runtime.program_id(),"profile":runtime.profile(),"fallback":runtime.fallback(),
            "accepted":state.accepted(),"work":work}),
            )
        };
        self.send(status(), false)?;
        loop {
            let body = match self.next()? {
                Command::Reply {
                    channel, id, value, ..
                } => match state.duplicate(&Reply { id, value }, &channel) {
                    Ok(true) => status(),
                    Ok(false) => Err("stale or unknown request identity".into()),
                    Err(e) => Err(e),
                },
                Command::Inspect { .. } => status(),
                Command::Checkpoint { .. } => checkpoint(&state),
                Command::Close { .. } => return self.close(),
                _ => Err("session already open".into()),
            };
            self.send(body, false)?;
        }
    }
}
