//! Interactive, process-local script host. The only effect of delivery is
//! recording an in-memory receipt. There is no transport or invitation sender.
use super::{
    Json, Result, Screen, explain,
    frames::{self, Frame},
};
use ebo_runtime::interactive::{
    Key,
    actions::{Intent, Receipt},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Write},
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    Show,
    Next,
    Goto { index: usize },
    Select { key: Key },
    Focus { key: Key },
    Preview { id: String },
    Cancel { id: String },
    Deliver { id: String },
    Quit,
}

struct Request {
    intent: Intent,
    generation: u64,
    cancelled: bool,
    receipt: Option<Receipt>,
}

struct Session<'a> {
    frames: Vec<Frame>,
    index: usize,
    generation: u64,
    screen: Screen,
    permits: BTreeSet<&'a str>,
    requests: BTreeMap<String, Request>,
    commits: u64,
}

impl Session<'_> {
    fn navigate(&mut self, index: usize) -> Result<Json> {
        let frame = self.frames.get(index).ok_or("frame out of range")?;
        let changed = self.screen.update(frame.render.clone()).map_err(explain)?;
        if self.screen.render() != Some(&frame.render) {
            return Err("screen differs from fresh render".into());
        }
        if self.index != index {
            self.generation += 1;
        }
        self.index = index;
        Ok(json!({"status":"rendered","changes":changed,"verified":true}))
    }

    fn apply(&mut self, op: Command) -> Result<Json> {
        let frame = &self.frames[self.index];
        match op {
            Command::Show => Ok(json!({"status":"details","frame":frame.info})),
            Command::Next => self.navigate(self.index + 1),
            Command::Goto { index } => self.navigate(index),
            Command::Select { key } => {
                self.screen.select(key).map_err(explain)?;
                Ok(json!({"status":"selected"}))
            }
            Command::Focus { key } => {
                self.screen.focus(key).map_err(explain)?;
                Ok(json!({"status":"focused"}))
            }
            Command::Preview { id } => {
                if self.requests.contains_key(&id)
                    || id.is_empty()
                    || id.len() > 128
                    || self.requests.len() >= 4096
                {
                    return Err("invalid, repeated or excessive intent ID".into());
                }
                let action = frame
                    .action
                    .as_ref()
                    .ok_or("no action declared in this screen")?;
                let key = self.screen.selected.as_ref().ok_or("select a card first")?;
                let [scope, subject] = key.as_slice() else {
                    return Err("expected a two-part card key".into());
                };
                let intent = Intent {
                    id: id.clone(),
                    base: frame.render.base.clone(),
                    key: [scope.clone(), subject.clone()],
                    add: [scope.clone(), action.clone(), subject.clone()],
                };
                self.screen.pending.insert(id.clone(), key.clone());
                let reply = json!({"status":"preview","intent":intent});
                self.requests.insert(
                    id,
                    Request {
                        intent,
                        generation: self.generation,
                        cancelled: false,
                        receipt: None,
                    },
                );
                Ok(reply)
            }
            Command::Cancel { id } => {
                let request = self.requests.get_mut(&id).ok_or("unknown intent")?;
                if request.receipt.is_some() {
                    return Err("already delivered, cancellation cannot undo a receipt".into());
                }
                request.cancelled = true;
                self.screen.pending.remove(&id);
                Ok(json!({"status":"cancelled","id":id}))
            }
            Command::Deliver { id } => {
                let request = self.requests.get_mut(&id).ok_or("unknown intent")?;
                if request.cancelled {
                    return Err("cancelled intent".into());
                }
                if !self.permits.contains(id.as_str()) {
                    return Err("host did not permit this intent".into());
                }
                if let Some(done) = &request.receipt {
                    return Ok(json!({"status":"replayed","receipt":done}));
                }
                let cards = frame
                    .cards
                    .as_ref()
                    .ok_or("no card policy for this frame")?;
                let eligible = cards
                    .local_recheck(&request.intent.key.to_vec())
                    .map_err(explain)?;
                let stale = self.generation != request.generation
                    || frame.render.base != request.intent.base
                    || frame.action.as_ref() != Some(&request.intent.add[1]);
                self.screen.pending.remove(&id);
                if !eligible || stale {
                    request.cancelled = true;
                    return Ok(
                        json!({"status":"refused","id":id,"stale":stale,"eligible":eligible,
                        "reason":if !eligible {"currently ineligible"}else{"stale revision, preview again"}}),
                    );
                }
                self.commits += 1;
                let receipt = Receipt {
                    id,
                    revision: frame.render.base.clone(),
                    sequence: self.commits,
                    digest: request.intent.digest(),
                };
                request.receipt = Some(receipt.clone());
                Ok(json!({"status":"recorded","receipt":receipt}))
            }
            Command::Quit => Ok(json!({"status":"closed"})),
        }
    }
    fn emit(&self, result: Result<Json>, out: &mut impl Write) -> Result<()> {
        let event = result.unwrap_or_else(|reason| json!({"status":"refused","reason":reason}));
        let frame = &self.frames[self.index];
        let response = json!({"event":event,"index":self.index,"frames":self.frames.len(),"caption":frame.info["caption"],
           "display":self.screen.describe(),"receipts":self.commits,"localOnly":true});
        writeln!(out, "{response}")
            .and_then(|_| out.flush())
            .map_err(explain)
    }
}

pub(super) fn run(file: &str, export: &str, locked: bool, mut args: &[&str]) -> Result<bool> {
    let mut permits = BTreeSet::new();
    while let ["--permit", id, rest @ ..] = args {
        if id.is_empty() || id.len() > 128 || !permits.insert(*id) {
            return Err("invalid or repeated permit".into());
        }
        args = rest;
    }
    if !args.is_empty() {
        return Err(crate::USAGE.into());
    }
    let frames = frames::load(file, export, locked, None, true)?;
    let mut session = Session {
        frames,
        index: 0,
        generation: 0,
        screen: Screen::default(),
        permits,
        requests: BTreeMap::new(),
        commits: 0,
    };
    let mut out = io::stdout().lock();
    let first = session.navigate(0)?;
    session.emit(Ok(first), &mut out)?;
    let mut stdin = io::stdin().lock();
    let mut line = String::new();
    loop {
        line.clear();
        use std::io::Read;
        if (&mut stdin)
            .take(65537)
            .read_line(&mut line)
            .map_err(explain)?
            == 0
        {
            break;
        }
        if line.len() > 65536 {
            return Err("UI command exceeds 64 KiB".into());
        }
        let command = serde_json::from_str(&line).map_err(explain);
        let stop = matches!(command, Ok(Command::Quit));
        let result = command.and_then(|op| session.apply(op));
        session.emit(result, &mut out)?;
        if stop {
            break;
        }
    }
    Ok(true)
}
