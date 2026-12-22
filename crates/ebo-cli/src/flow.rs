use crate::app::{Result, call};
use ebo_modules::{Program, Source};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    sync::mpsc,
    thread,
};

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
struct Policy {
    replies: Value,
    files: BTreeMap<String, String>,
    marker: Option<String>,
    deadline: Option<Instant>,
    cancelled: AtomicBool,
}
impl Policy {
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire)
            || self
                .marker
                .as_ref()
                .is_some_and(|f| std::path::Path::new(f).exists())
            || self.deadline.is_some_and(|d| Instant::now() >= d)
        {
            return Err("task group cancelled".into());
        }
        Ok(())
    }
}
fn handle(p: &Program, name: &str, input: Value, policy: &Policy) -> Result<Value> {
    policy.check()?;
    let mut reader: Option<io::BufReader<fs::File>> = None;
    let mut generation = 0u64;
    let mut action = call(p, name, vec![input])?;
    for _ in 0..64 {
        policy.check()?;
        match action["tag"].as_str() {
            Some("Open" | "ReadLine" | "Close") => {
                let reply = if action["tag"] == "Open" {
                    if reader.is_some() {
                        return Err("reader already open".into());
                    }
                    let key = action["key"].as_str().ok_or("missing file key")?;
                    let file = policy.files.get(key).ok_or("missing read grant")?;
                    if !fs::metadata(file).map_err(|e| e.to_string())?.is_file() {
                        return Err("expected regular input".into());
                    }
                    reader = Some(io::BufReader::new(
                        fs::File::open(file).map_err(|e| e.to_string())?,
                    ));
                    generation += 1;
                    Value::from(generation)
                } else {
                    if action["handle"].as_u64() != Some(generation) || reader.is_none() {
                        return Err("consumed reader".into());
                    }
                    generation += 1;
                    if action["tag"] == "Close" {
                        reader = None;
                        Value::Bool(true)
                    } else {
                        let mut line = String::new();
                        let n = reader
                            .as_mut()
                            .unwrap()
                            .take(1048577)
                            .read_line(&mut line)
                            .map_err(|e| e.to_string())?;
                        if n > 1048576 {
                            return Err("file row exceeds 1 MiB".into());
                        }
                        serde_json::json!({"line":line.trim_end_matches(['\r','\n']),"eof":n==0,"handle":generation})
                    }
                };
                action = call(p, "resume", vec![action["state"].take(), reply])?;
            }
            Some("Done") => {
                if reader.is_some() {
                    return Err("unclosed reader".into());
                }
                return action
                    .get_mut("value")
                    .map(Value::take)
                    .ok_or("missing result".into());
            }
            Some("Ask") => {
                let key = action["key"].as_str().ok_or("expected a reply key")?;
                let answer = policy
                    .replies
                    .get(key)
                    .ok_or_else(|| format!("blocked observation {key}"))?;
                action = call(p, "resume", vec![action["state"].take(), answer.clone()])?;
            }
            _ => return Err("expected Ask or Done".into()),
        }
    }
    Err("transition limit exceeded".into())
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let [path, name, jobs, opts @ ..] = args.as_slice() else {
        return Err("expected stream FILE FUNCTION WORKERS [--replies FILE]".into());
    };
    let n = jobs
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=16).contains(n))
        .ok_or("expected 1..16 workers")?;
    let mut policy = Policy {
        replies: Value::Null,
        files: BTreeMap::new(),
        marker: None,
        deadline: None,
        cancelled: AtomicBool::new(false),
    };
    for option in opts.chunks(2) {
        let [flag, arg] = option else {
            return Err("missing stream option value".into());
        };
        match flag.as_str() {
            "--replies" => {
                policy.replies =
                    serde_json::from_reader(fs::File::open(arg).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?
            }
            "--cancel-file" => policy.marker = Some(arg.clone()),
            "--timeout-ms" => {
                policy.deadline = Some(
                    Instant::now()
                        .checked_add(Duration::from_millis(
                            arg.parse().map_err(|_| "invalid timeout")?,
                        ))
                        .ok_or("deadline overflow")?,
                )
            }
            "--read" => {
                let (k, v) = arg.split_once('=').ok_or("expected key=path")?;
                if policy.files.insert(k.into(), v.into()).is_some() {
                    return Err("duplicate file grant".into());
                }
            }
            _ => return Err("unknown stream option".into()),
        }
    }
    policy.check()?;
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    thread::scope(|scope| {
        let mut workers = vec![];
        for _ in 0..n {
            let (send, rx) = mpsc::sync_channel::<Value>(1);
            let (tx, recv) = mpsc::sync_channel(1);
            let source = Source::new(path, text.clone());
            let policy = &policy;
            thread::Builder::new()
                .stack_size(32 << 20)
                .spawn_scoped(scope, move || {
                    let p = Program::link(source, |_, _| {
                        Err("stream requires a standalone module".into())
                    })
                    .map_err(|e| e.to_string());
                    while let Ok(row) = rx.recv() {
                        let result = match &p {
                            Ok(p) => handle(p, name, row, policy),
                            Err(e) => Err(e.clone()),
                        };
                        if result.is_err() {
                            policy.cancelled.store(true, Ordering::Release);
                        }
                        if tx.send(result).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            workers.push((send, recv));
        }
        let mut stdin = io::stdin().lock();
        let mut stdout = io::stdout().lock();
        let mut count = 0;
        loop {
            policy.check()?;
            let mut used = 0;
            for (send, _) in &workers {
                let mut line = String::new();
                let size = stdin
                    .by_ref()
                    .take(1048577)
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                if size == 0 {
                    break;
                }
                if size > 1048576 {
                    return Err("row exceeds 1 MiB".to_string());
                }
                let row = serde_json::from_str(&line)
                    .map_err(|e| format!("line {}: {e}", count + used + 1))?;
                send.send(row).map_err(|_| "worker unavailable")?;
                used += 1;
            }
            let mut batch = vec![];
            for (_, recv) in &workers[..used] {
                let row = recv
                    .recv()
                    .map_err(|_| "worker stopped")?
                    .map_err(|e| format!("line {}: {e}", count + batch.len() + 1))?;
                batch.push(row);
            }
            for row in batch {
                writeln!(stdout, "{row}").map_err(|e| e.to_string())?;
            }
            stdout.flush().map_err(|e| e.to_string())?;
            count += used;
            if used < n {
                return Ok(true);
            }
        }
    })
}
