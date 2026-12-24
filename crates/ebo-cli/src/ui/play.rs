//! What `ebo app ui play` needs from the host: the frames, the screen and the
//! card policy. The session is `lang/play.ebo`.
use super::{
    Result, Screen, explain,
    frames::{self, Frame},
};
use crate::system::{
    System,
    values::{field, list, record, size, text, word},
};
use ebo_runtime::{
    interactive::{Key, actions::Intent},
    lang::{Host, Tool},
    program::Value,
};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::io::{self, Write};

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

impl Command {
    /// The operation and what it names.
    fn value(self) -> Value {
        let key = |k: Key| list(k.into_iter().map(text));
        let (op, name, part) = match self {
            Self::Show => ("show", "", Value::Null),
            Self::Next => ("next", "", Value::Null),
            Self::Goto { index } => ("goto", "index", Value::Integer(index as i64)),
            Self::Select { key: k } => ("select", "key", key(k)),
            Self::Focus { key: k } => ("focus", "key", key(k)),
            Self::Preview { id } => ("preview", "id", text(id)),
            Self::Cancel { id } => ("cancel", "id", text(id)),
            Self::Deliver { id } => ("deliver", "id", text(id)),
            Self::Quit => ("quit", "", Value::Null),
        };
        if name.is_empty() {
            record([("op", text(op))])
        } else {
            record([("op", text(op)), (name, part)])
        }
    }
}

#[derive(Default)]
struct Session {
    frames: Vec<Frame>,
    screen: Screen,
    system: System,
}

fn texts(value: &Value) -> Result<Vec<String>> {
    crate::system::values::items(value)?
        .iter()
        .map(|v| word(v).map(str::to_owned))
        .collect()
}

impl Session {
    fn frame(&self, index: &Value) -> Result<&Frame> {
        Ok(self.frames.get(size(index)?).ok_or("frame out of range")?)
    }

    fn perform_ui(&mut self, primitive: &str, value: &Value) -> Result<Option<Value>> {
        Ok(Some(match primitive {
            "loadFrames" => {
                let file = word(field(value, "file")?)?;
                let export = word(field(value, "export")?)?;
                let locked = matches!(field(value, "locked")?, Value::Bool(true));
                self.frames = frames::load(file, export, locked, None, true)?;
                Value::Integer(self.frames.len() as i64)
            }
            // The answer is what changed, as JSON.
            "navigate" => {
                let render = self.frame(value)?.render.clone();
                let changed = self.screen.update(render.clone()).map_err(explain)?;
                if self.screen.render() != Some(&render) {
                    return Err("screen differs from fresh render".into());
                }
                text(json!(changed).to_string())
            }
            "frame" => {
                let frame = self.frame(value)?;
                let action = frame.action.as_deref().map_or(Value::Null, text);
                record([
                    ("action", action),
                    ("base", text(frame.render.base.as_str())),
                ])
            }
            "frameInfo" => text(self.frame(value)?.info.to_string()),
            "screenSelect" => {
                self.screen.select(texts(value)?).map_err(explain)?;
                Value::Null
            }
            "screenFocus" => {
                self.screen.focus(texts(value)?).map_err(explain)?;
                Value::Null
            }
            "selected" => match &self.screen.selected {
                Some(key) => list(key.iter().map(|k| text(k.as_str()))),
                None => Value::Null,
            },
            "pendingAdd" => {
                let id = word(field(value, "id")?)?.to_owned();
                let key = texts(field(value, "key")?)?;
                self.screen.pending.insert(id, key);
                Value::Null
            }
            "pendingRemove" => {
                self.screen.pending.remove(word(value)?);
                Value::Null
            }
            // Whether the card of a key may still be acted on.
            "eligible" => {
                let frame = self.frame(field(value, "index")?)?;
                let cards = frame
                    .cards
                    .as_ref()
                    .ok_or("no card policy for this frame")?;
                let key = texts(field(value, "key")?)?;
                Value::Bool(cards.local_recheck(&key).map_err(explain)?)
            }
            "digest" => {
                let intent: Intent = serde_json::from_str(word(value)?).map_err(explain)?;
                text(intent.digest())
            }
            "parseCommand" => serde_json::from_str::<Command>(word(value)?)
                .map_err(explain)?
                .value(),
            "emit" => {
                let index = field(value, "index")?;
                let event: Json =
                    serde_json::from_str(word(field(value, "event")?)?).map_err(explain)?;
                let response = json!({"event":event,"index":size(index)?,
                    "frames":self.frames.len(),"caption":self.frame(index)?.info["caption"],
                    "display":self.screen.describe(),
                    "receipts":size(field(value, "receipts")?)?,"localOnly":true});
                let mut out = io::stdout().lock();
                writeln!(out, "{response}")
                    .and_then(|_| out.flush())
                    .map_err(explain)?;
                Value::Null
            }
            _ => return Ok(None),
        }))
    }
}

impl Host for Session {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match self.perform_ui(primitive, &value)? {
            Some(answer) => Ok(answer),
            None => self.system.perform(primitive, value),
        }
    }
}

pub(super) fn run(file: &str, export: &str, locked: bool, args: &[&str]) -> Result<bool> {
    let args = list(args.iter().map(|a| text(*a)));
    let arguments = vec![text(file), text(export), Value::Bool(locked), args];
    Tool::named("play").run("start", arguments, &mut Session::default())?;
    Ok(true)
}
