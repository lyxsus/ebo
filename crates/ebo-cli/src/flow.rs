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
    contract: Option<std::collections::BTreeSet<String>>,
    history: String,
    replies: Value,
    handlers: Value,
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
    let replay = policy.history == "replay";
    let original = if replay {
        input.get("input").ok_or("missing recorded input")?.clone()
    } else {
        input.clone()
    };
    let mut steps = vec![];
    let mut action = call(p, name, vec![original.clone()])?;
    let mut live = None;
    let mut bytes = 0usize;
    let mut signature = std::collections::BTreeSet::new();
    for _ in 0..64 {
        policy.check()?;
        let tag = action["tag"].as_str().ok_or("expected action")?;
        if tag != "Done" {
            let key = action["key"].as_str().unwrap_or("*");
            let effect = format!("{tag}:{key}");
            if let Some(allowed) = &policy.contract
                && !allowed.contains(&effect)
                && !allowed.contains(&format!("{tag}:*"))
            {
                return Err(format!("undeclared effect {effect}"));
            }
            signature.insert(effect);
        }
        if replay && tag != "Done" {
            let row = &input["steps"][steps.len()];
            if row["request"] != action {
                return Err("replay request mismatch".into());
            }
            let reply = &row["reply"];
            if matches!(tag, "Open" | "ReadLine" | "Close") {
                generation += 1;
            }
            match tag {
                "Open" if live.is_none() && reply.as_u64() == Some(generation) => {
                    live = reply.as_u64()
                }
                "ReadLine"
                    if live.is_some()
                        && live == action["handle"].as_u64()
                        && reply["handle"].as_u64() == Some(generation)
                        && reply["line"].is_string()
                        && reply["eof"].is_boolean() =>
                {
                    live = reply["handle"].as_u64()
                }
                "Close" if live.is_some() && live == action["handle"].as_u64() && reply == true => {
                    live = None
                }
                "Get" if reply.is_string() => (),
                "Process" if reply.is_boolean() => (),
                "Clock" if reply.as_i64().is_some_and(|n| n >= 0) => (),
                "Ask" if row.get("reply").is_some() => (),
                _ => return Err("invalid replay resource or observation type".into()),
            }
            steps.push(row.clone());
            action = call(p, "resume", vec![action["state"].take(), reply.clone()])?;
            continue;
        }
        let mut resume = |mut request: Value, reply: Value| -> Result<Value> {
            if policy.history == "record" {
                let row = serde_json::json!({"request":request,"reply":reply});
                bytes += row.to_string().len();
                if bytes > 8 << 20 {
                    return Err("history exceeds 8 MiB".into());
                }
                steps.push(row)
            }
            call(p, "resume", vec![request["state"].take(), reply])
        };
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
                action = resume(action, reply)?;
            }
            Some("Done") => {
                if reader.is_some() {
                    return Err("unclosed reader".into());
                }
                let value = action
                    .get_mut("value")
                    .map(Value::take)
                    .ok_or("missing result")?;
                if live.is_some() {
                    return Err("unclosed replay handle".into());
                }
                if !policy.history.is_empty() {
                    let envelope = serde_json::json!({"program":p.module(0).digest,"entry":name,"input":original,"steps":steps,"effects":signature,"value":value});
                    if replay && envelope != input {
                        return Err("history mismatch".into());
                    }
                    if !replay {
                        return Ok(envelope);
                    }
                }
                return Ok(value);
            }
            Some(tag @ ("Clock" | "Get" | "Process")) => {
                let key = action["key"].as_str().ok_or("expected observation key")?;
                let answer = if let Some(reply) = policy.replies.get(format!("{tag}:{key}")) {
                    reply.clone()
                } else {
                    policy.acquire(tag, key)?
                };
                if !matches!(
                    (tag, &answer),
                    ("Get", Value::String(_)) | ("Process", Value::Bool(_))
                ) && !(tag == "Clock" && answer.as_i64().is_some_and(|n| n >= 0))
                {
                    return Err("invalid handler reply type".into());
                }
                policy.check()?;
                action = resume(action, answer)?;
            }
            Some("Ask") => {
                let key = action["key"].as_str().ok_or("expected a reply key")?;
                let answer = policy
                    .replies
                    .get(key)
                    .ok_or_else(|| format!("blocked observation {key}"))?;
                action = resume(action, answer.clone())?;
            }
            _ => return Err("unknown stream action".into()),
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
        contract: None,
        history: String::new(),
        replies: Value::Null,
        handlers: Value::Null,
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
            "--history"
                if policy.history.is_empty() && matches!(arg.as_str(), "record" | "replay") =>
            {
                policy.history = arg.clone()
            }
            "--contract" if policy.contract.is_none() => {
                policy.contract = Some(
                    serde_json::from_reader(fs::File::open(arg).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?,
                )
            }
            "--handlers" => {
                if !policy.handlers.is_null() {
                    return Err("duplicate handler file".into());
                }
                policy.handlers =
                    serde_json::from_reader(fs::File::open(arg).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                if !policy.handlers.is_object() {
                    return Err("expected handler grants".into());
                }
            }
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
                let limit = if policy.history == "replay" {
                    16 << 20
                } else {
                    1 << 20
                };
                let size = stdin
                    .by_ref()
                    .take((limit + 1) as u64)
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                if size == 0 {
                    break;
                }
                if size > limit {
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
impl Policy {
    fn acquire(&self, tag: &str, key: &str) -> Result<Value> {
        let grant = self
            .handlers
            .get(tag)
            .and_then(|m| m.get(key))
            .ok_or_else(|| format!("no {tag} grant for {key}"))?;
        let timeout = self.deadline.map_or(Duration::from_secs(10), |t| {
            t.saturating_duration_since(Instant::now())
                .min(Duration::from_secs(10))
        });
        if timeout.is_zero() {
            return Err("deadline expired".into());
        }
        match tag {
            "Clock" if grant == true => Ok(Value::from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?
                    .as_secs(),
            )),
            "Get" => {
                let url = url::Url::parse(grant.as_str().ok_or("expected URL grant")?)
                    .map_err(|e| e.to_string())?;
                if !matches!(url.scheme(), "https" | "http")
                    || url.password().is_some()
                    || !url.username().is_empty()
                {
                    return Err("expected HTTP(S) URL without credentials".into());
                }
                let r = ureq::AgentBuilder::new()
                    .redirects(0)
                    .timeout(timeout)
                    .build()
                    .get(url.as_str())
                    .call()
                    .map_err(|_| "GET failed")?;
                if !(200..300).contains(&r.status()) {
                    return Err("non-success HTTP response".into());
                }
                let mut body = String::new();
                r.into_reader()
                    .take(1048577)
                    .read_to_string(&mut body)
                    .map_err(|e| e.to_string())?;
                if body.len() > 1048576 {
                    return Err("response exceeds 1 MiB".into());
                }
                Ok(body.into())
            }
            "Process" => {
                use std::process::{Command, Stdio};
                let argv: Vec<String> =
                    serde_json::from_value(grant.clone()).map_err(|e| e.to_string())?;
                let exe = argv
                    .first()
                    .filter(|p| std::path::Path::new(p).is_absolute())
                    .ok_or("expected absolute executable path")?;
                let start = Instant::now();
                let mut child = Command::new(exe)
                    .args(&argv[1..])
                    .env_clear()
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| e.to_string())?;
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => return Ok(status.success().into()),
                        Ok(None) if start.elapsed() < timeout && self.check().is_ok() => {
                            thread::sleep(Duration::from_millis(5))
                        }
                        _ => {
                            let _ = child.kill();
                            child.wait().map_err(|e| e.to_string())?;
                            return Err("process interrupted".into());
                        }
                    }
                }
            }
            _ => Err("invalid observation grant".into()),
        }
    }
}

pub fn limit(args: Vec<String>) -> Result<bool> {
    use std::{
        io::{Seek, SeekFrom},
        process::{Command, Stdio},
    };
    let [ms, file, name, json] = args.as_slice() else {
        return Err("limit MS FILE ENTRY JSON_ARRAY".into());
    };
    let budget = Duration::from_millis(ms.parse().map_err(|_| "invalid milliseconds")?);
    let start = Instant::now();
    let run = || -> io::Result<bool> {
        let mut out = tempfile::tempfile()?;
        let mut child = Command::new(std::env::current_exe()?)
            .args(["apply", file, name, json])
            .env(
                ebo_runtime::memory::VARIABLE,
                ebo_runtime::memory::inherited(),
            )
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .spawn()?;
        loop {
            if start.elapsed() >= budget {
                let _ = child.kill();
                child.wait()?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "execution deadline exceeded",
                ));
            }
            if let Some(status) = child.try_wait()? {
                if status.success() {
                    out.seek(SeekFrom::Start(0))?;
                    io::copy(&mut out, &mut io::stdout())?;
                }
                return Ok(status.success());
            }
            thread::sleep(Duration::from_millis(1));
        }
    };
    run().map_err(|e| e.to_string())
}
