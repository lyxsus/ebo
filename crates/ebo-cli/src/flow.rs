use crate::app::{Result, call};
use ebo_modules::{Program, Source};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    sync::mpsc,
    thread,
};

fn handle(p: &Program, name: &str, input: Value, replies: &Value) -> Result<Value> {
    let mut action = call(p, name, vec![input])?;
    for _ in 0..64 {
        match action["tag"].as_str() {
            Some("Done") => {
                return action
                    .get_mut("value")
                    .map(Value::take)
                    .ok_or("missing result".into());
            }
            Some("Ask") => {
                let key = action["key"].as_str().ok_or("expected a reply key")?;
                let answer = replies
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
    let replies: Value = match opts {
        [] => Value::Null,
        [flag, p] if flag == "--replies" => {
            serde_json::from_reader(fs::File::open(p).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?
        }
        _ => return Err("expected --replies FILE".into()),
    };
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    thread::scope(|scope| {
        let mut workers = vec![];
        for _ in 0..n {
            let (send, rx) = mpsc::sync_channel::<Value>(1);
            let (tx, recv) = mpsc::sync_channel(1);
            let source = Source::new(path, text.clone());
            let replies = &replies;
            thread::Builder::new()
                .stack_size(32 << 20)
                .spawn_scoped(scope, move || {
                    let p = Program::link(source, |_, _| {
                        Err("stream requires a standalone module".into())
                    })
                    .map_err(|e| e.to_string());
                    while let Ok(row) = rx.recv() {
                        let result = match &p {
                            Ok(p) => handle(p, name, row, replies),
                            Err(e) => Err(e.clone()),
                        };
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
