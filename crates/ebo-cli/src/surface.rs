//! Device ports for pure Ebo applications. Only initialization may read local RDF.
use crate::app::{self, Result};
use ebo_runtime::program::{Caller, Value, offline_calls};
use serde_json::{Value as Json, json};
use std::io::{self, IsTerminal, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
mod artifacts;
mod illustration;
mod reading;
mod web;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn invoke(
    call: &mut Caller<'_>,
    entry: &str,
    data: &Value,
    local: &Value,
    event: Json,
) -> Result<(Value, Value, Json)> {
    let answer = call(
        entry,
        vec![data.clone(), local.clone(), app::decode(event)?],
    )
    .map_err(err)?;
    let Value::Record(r) = answer else {
        return Err("expected a transition".into());
    };
    let next = r.get("state").ok_or("missing state")?.clone();
    let shared = r.get("data").unwrap_or(data).clone();
    let frame = app::encode(r.get("frame").ok_or("missing frame")?.clone())?;
    if !frame.is_object() {
        return Err("expected a frame record".into());
    }
    Ok((shared, next, frame))
}

pub fn run(op: &str, args: &[String]) -> Result<bool> {
    if let [flag, port] = args
        && flag == "--connect"
        && op == "terminal"
    {
        return client(port.parse::<u16>().map_err(err)?);
    }
    let (file, name) = match args {
        [file] if op == "terminal" => (file, "initial"),
        [file, entry] if op == "terminal" => (file, entry.as_str()),
        [file, _, _] if op == "surface" => (file, "initial"),
        _ => return Err(crate::USAGE.into()),
    };
    let mut data = crate::host::selected(file, name)?;
    let p = app::link(file)?;
    offline_calls(&p, |call| {
        if op == "surface" {
            return web::serve(call, data, args[1].parse::<u16>().map_err(err)?, &args[2]);
        }
        let mut local = Value::Null;
        terminal(|event| {
            if event["kind"] == "tick" {
                return Ok(None);
            }
            let (d, s, frame) = invoke(call, "terminal", &data, &local, event)?;
            data = d;
            local = s;
            Ok(Some(frame))
        })
    })
    .map_err(err)?
}

fn client(port: u16) -> Result<bool> {
    let base = format!("http://127.0.0.1:{port}");
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(12))
        .build();
    let mut session = Json::Null;
    let mut serial = json!(0);
    let mut revision = String::new();
    terminal(|event| {
        if event["kind"] == "tick"
            && agent
                .get(&format!("{base}/revision"))
                .call()
                .map_err(err)?
                .into_string()
                .map_err(err)?
                == revision
        {
            return Ok(None);
        }
        let body = json!({"session":session,"serial":serial,"event":event});
        let answer = agent
            .post(&format!("{base}/keys"))
            .set("Origin", &base)
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
            .map_err(err)?;
        let frame: Json = serde_json::from_reader(answer.into_reader()).map_err(err)?;
        session = frame["session"].clone();
        serial = frame["serial"].clone();
        revision = frame["revision"].to_string();
        Ok(Some(frame))
    })
}
fn stty(args: &[&str]) -> Result<String> {
    let out = Command::new("/bin/stty")
        .args(args)
        .stdin(Stdio::inherit())
        .output()
        .map_err(err)?;
    if !out.status.success() {
        return Err("cannot configure terminal".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}
struct Guard(String);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = stty(&[&self.0]);
        let _ = write!(io::stdout(), "\x1b[0m\x1b[?25h\x1b[?1049l");
    }
}
fn key(r: &mut impl Read) -> Result<Option<(String, String)>> {
    let mut b = [0; 1];
    if r.read(&mut b).map_err(err)? == 0 {
        return Ok(None);
    }
    let k = match b[0] {
        3 | 4 => "interrupt",
        9 => "tab",
        10 | 13 => "enter",
        8 | 127 => "backspace",
        27 => {
            let mut seq = Vec::new();
            while seq.len() < 8 && r.read(&mut b).map_err(err)? == 1 {
                seq.push(b[0]);
                if b[0].is_ascii_alphabetic() || b[0] == 126 {
                    break;
                }
            }
            match seq.as_slice() {
                b"[A" => "up",
                b"[B" => "down",
                b"[C" => "right",
                b"[D" => "left",
                b"[5~" => "pageup",
                b"[6~" => "pagedown",
                _ => "escape",
            }
        }
        0..=31 => "control",
        n => {
            let mut buf = vec![n];
            for _ in 1..n.leading_ones().min(4) {
                if r.read(&mut b).map_err(err)? == 0 {
                    break;
                }
                buf.push(b[0]);
            }
            let input = String::from_utf8_lossy(&buf).into_owned();
            return Ok(Some((input.clone(), input)));
        }
    };
    Ok(Some((k.to_string(), String::new())))
}
fn terminal(mut dispatch: impl FnMut(Json) -> Result<Option<Json>>) -> Result<bool> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("interactive terminal required".into());
    }
    let _guard = Guard(stty(&["-g"])?);
    stty(&["raw", "-echo", "min", "0", "time", "1"])?;
    let mut out = io::stdout();
    write!(out, "\x1b[?1049h\x1b[?25l").map_err(err)?;
    let mut input = io::stdin().lock();
    let mut now = Instant::now();
    let mut start = true;
    let mut dim = (24, 80);
    loop {
        let (kind, event, text) = if start {
            ("start", String::new(), String::new())
        } else if let Some((k, v)) = key(&mut input)? {
            if k == "interrupt" {
                return Ok(true);
            }
            ("key", k, v)
        } else if now.elapsed() > Duration::from_millis(650) {
            ("tick", String::new(), String::new())
        } else {
            continue;
        };
        let mut action = kind;
        if start || kind == "tick" {
            now = Instant::now();
            let size = stty(&["size"])?;
            if let Some((h, w)) = size.split_once(' ') {
                let d = (
                    h.parse::<usize>().unwrap_or(24).clamp(6, 500),
                    w.parse::<usize>().unwrap_or(80).clamp(12, 1000),
                );
                if d != dim && !start {
                    action = "resize"
                }
                dim = d;
            }
        }
        start = false;
        let (h, w) = dim;
        let Some(frame) =
            dispatch(json!({"kind":action,"event":event,"input":text,"height":h-5,"width":w}))?
        else {
            continue;
        };
        if frame["quit"] == true {
            return Ok(true);
        }
        let mut screen = String::from("\x1b[2J");
        let mut line = |i: usize, text: &Json, style: &str| {
            let clean: String = text
                .as_str()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(w - 1)
                .collect();
            let code = match style {
                "title" => "1",
                "cursor" => "7;1",
                "muted" => "2",
                "accent" => "1;36",
                _ => "0",
            };
            screen.push_str(&format!("\x1b[{i};1H\x1b[{code}m{clean}\x1b[0m"))
        };
        for (i, row) in frame["lines"]
            .as_array()
            .ok_or("expected lines")?
            .iter()
            .take(h - 1)
            .enumerate()
        {
            line(i + 1, &row["text"], row["style"].as_str().unwrap_or(""))
        }
        line(h, &frame["footer"], "muted");
        out.write_all(screen.as_bytes())
            .and_then(|_| out.flush())
            .map_err(err)?;
    }
}

pub(super) fn decode_stream() -> std::process::ExitCode {
    artifacts::decode_stream()
}
