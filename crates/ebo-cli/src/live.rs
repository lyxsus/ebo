//! One local owner for the lifetime of stdin. Flush each receipt before
//! accepting the next graph edit so a slow consumer applies backpressure.
use crate::app::{Result, link};
use ebo_runtime::program::live::Process;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::io::{self, BufRead, Read, Write};

const MAX_LINE: usize = 1 << 20;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Request {
    Edit {
        base: u64,
        #[serde(default)]
        add: String,
        #[serde(default)]
        remove: String,
    },
    Cancel {
        cancel: bool,
    },
    Inspect {
        inspect: bool,
    },
}

fn send(out: &mut impl Write, process: &Process<'_>, mut reply: Json) -> Result<()> {
    reply["revision"] = process.revision().into();
    if process.exhausted() {
        reply["exhausted"] = true.into();
    }
    writeln!(out, "{reply}")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

pub fn run(args: &[String]) -> Result<bool> {
    let [file, entry] = args else {
        return Err(crate::USAGE.into());
    };
    let program = link(file)?;
    let mut deny = |_: &str, _: &str| Err("live handlers cannot read external graphs".into());
    let (mut process, initial) = Process::open(&program, entry, &mut deny)?;
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut ready = json!({"status": "ready"});
    if let Some(output) = initial {
        ready["output"] = output;
    }
    send(&mut out, &process, ready)?;

    let mut line = Vec::new();
    while !process.exhausted() {
        line.clear();
        input
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            break;
        }
        let result = if line.len() > MAX_LINE {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n').map_err(|e| e.to_string())?;
            }
            Err("live request exceeds 1 MiB".into())
        } else if !line.trim_ascii_start().starts_with(b"{") {
            Err("expected a JSON object".into())
        } else {
            match serde_json::from_slice(&line) {
                Ok(Request::Inspect { inspect: true }) => {
                    send(
                        &mut out,
                        &process,
                        json!({
                            "status": "running",
                            "stages": process.stages().collect::<Vec<_>>(),
                        }),
                    )?;
                    continue;
                }
                Ok(Request::Edit { base, .. }) if base != process.revision() => {
                    send(
                        &mut out,
                        &process,
                        json!({
                            "status":"error", "error":"stale feed revision",
                            "resnapshot":true,
                        }),
                    )?;
                    continue;
                }
                Ok(Request::Edit { base, add, remove }) => process.apply(base, &add, &remove),
                Ok(Request::Cancel { cancel: true }) => {
                    process.cancel();
                    send(&mut out, &process, json!({"status": "cancelled"}))?;
                    return Ok(true);
                }
                _ => Err("expected a graph edit with base, inspect or cancel".into()),
            }
        };
        let reply = match result {
            Ok(Some(output)) => json!({"status": "accepted", "output": output}),
            Ok(None) => json!({"status": "idle"}),
            Err(error) => json!({"status": "error", "error": error}),
        };
        send(&mut out, &process, reply)?;
    }
    process.cancel();
    Ok(true)
}
