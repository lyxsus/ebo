//! Finite keyed mailboxes. Serialize each identity and merge replies in input order.
use crate::app::{Result, call, link};
use serde_json::{Value, json};
use std::collections::BTreeMap;
pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, handler, n, input] = args.as_slice() else {
        return Err("actors FILE HANDLER WORKERS BATCH".into());
    };
    let n = n.parse::<usize>().map_err(|_| "invalid workers")?;
    if !(1..=16).contains(&n) {
        return Err("expected 1..16 workers".into());
    }
    let batch: Value =
        serde_json::from_reader(std::fs::File::open(input).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut queues = BTreeMap::<String, Vec<(usize, Value)>>::new();
    let messages = batch["messages"].as_array().ok_or("expected messages")?;
    if messages.len() > 65536 {
        return Err("mailbox budget exceeded".into());
    }
    for (i, m) in messages.iter().enumerate() {
        let key = m["to"].as_str().ok_or("expected actor key")?;
        queues
            .entry(key.to_string())
            .or_default()
            .push((i, m.get("body").ok_or("missing body")?.clone()));
    }
    let mut states = batch["states"]
        .as_object()
        .ok_or("expected states")?
        .clone();
    let mut jobs = Vec::new();
    for (key, q) in queues {
        let init = states.remove(&key).ok_or("unknown actor")?;
        jobs.push((key, init, q));
    }
    let queue = std::sync::Mutex::new(jobs);
    let mut replies = vec![Value::Null; messages.len()];
    std::thread::scope(|scope| -> Result<()> {
        let mut workers = vec![];
        for _ in 0..n {
            workers.push(
                std::thread::Builder::new()
                    .stack_size(32 << 20)
                    .spawn_scoped(scope, || -> Result<Vec<_>> {
                        let program = link(file)?;
                        let mut done = vec![];
                        loop {
                            let Some((key, mut state, q)) =
                                queue.lock().map_err(|_| "scheduler failed")?.pop()
                            else {
                                break;
                            };
                            let mut out = vec![];
                            for (i, body) in q {
                                let r = call(&program, handler, vec![state, body])?;
                                state = r.get("state").ok_or("missing state")?.clone();
                                out.push((i, r.get("value").ok_or("missing value")?.clone()));
                            }
                            done.push((key, state, out));
                        }
                        Ok(done)
                    })
                    .map_err(|e| e.to_string())?,
            );
        }
        for worker in workers {
            for (key, state, out) in worker.join().map_err(|_| "actor worker failed")?? {
                states.insert(key, state);
                for (i, v) in out {
                    replies[i] = v
                }
            }
        }
        Ok(())
    })?;
    println!("{}", json!({"states":states,"replies":replies}));
    Ok(true)
}
