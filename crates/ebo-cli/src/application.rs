//! An Ebo function sees an immutable dataset. Only the host can commit its proposal.
use crate::{
    app::{Result, decode, encode, link},
    db,
};
use ebo_runtime::{
    program::{Value, offline_call},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    io::Read,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
};
use tiny_http::{Header, Method, Request, Response, Server};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn graph(value: Option<Value>) -> Result<String> {
    match value {
        Some(Value::Graph(g)) => Ok(g.dataset.to_ebo()),
        _ => Err("expected a graph in the transaction delta".into()),
    }
}
pub fn invoke(
    p: &ebo_modules::Program,
    file: &str,
    base: &str,
    f: &str,
    input: Json,
    write: bool,
    request: Option<&str>,
) -> Result<Json> {
    let (revision, text) = db::snapshot(file, base).map_err(err)?;
    let data = Data::new(format!("{file}@{revision}"), db::parse(&text).map_err(err)?);
    evaluate(p, file, data, revision, f, input, write, request, None)
}
#[allow(clippy::too_many_arguments)]
fn evaluate(
    p: &ebo_modules::Program,
    file: &str,
    data: Data,
    revision: u64,
    f: &str,
    input: Json,
    write: bool,
    request: Option<&str>,
    slice: Option<(&str, &str)>,
) -> Result<Json> {
    let identity = request.map(|_| json!([revision, f, input]).to_string());
    let result =
        offline_call(p, f, vec![Value::Graph(Rc::new(data)), decode(input)?]).map_err(err)?;
    if !write {
        return Ok(json!({"revision":revision,"value":encode(result)?}));
    }
    let Value::Record(mut fields) = result else {
        return Err("expected a transaction decision".into());
    };
    let value = encode(fields.remove("value").ok_or("missing decision value")?)?;
    match fields.remove("commit") {
        Some(Value::Bool(false)) if fields.is_empty() => {
            if let Some(id) = request {
                let key = json!([identity, false, value]).to_string();
                let response = json!({"revision":revision,"committed":false,"value":value,"receipt":{"revision":revision,"approved":false}});
                return db::refuse(file, revision, id, &key, &response).map_err(err);
            }
            // Approvals are checked while committing. A refusal must not
            // describe a revision that has since been replaced either.
            if db::head(file).map_err(err)? != revision {
                return Err("stale revision".into());
            }
            Ok(json!({"revision":revision,"committed":false,"value":value}))
        }
        Some(Value::Bool(true)) if fields.len() == 2 => {
            let del = graph(fields.remove("delete"))?;
            let add = graph(fields.remove("insert"))?;
            if let Some((axis, term)) = slice {
                for source in [&del, &add] {
                    db::check_slice(source, axis, term).map_err(err)?
                }
            }
            let key = json!([identity, del, add, value]).to_string();
            let receipt = db::apply_once(
                file,
                revision,
                del,
                add,
                request.map(|id| (id, key.as_str())),
            )
            .map_err(err)?;
            Ok(
                json!({"revision":receipt["revision"],"committed":true,"value":value,"receipt":receipt}),
            )
        }
        _ => Err("expected commit, value and both delta graphs on approval".into()),
    }
}
pub fn run(args: Vec<String>) -> Result<bool> {
    if let [op, file, path, policy] = args.as_slice()
        && op == "session"
    {
        use std::io::{BufRead, Write};
        let check = match policy.as_str() {
            "checked" => true,
            "vm" => false,
            _ => return Err("expected checked or vm".into()),
        };
        let p = link(path)?;
        let mut vm = ebo_runtime::program::vm::Prepared::new(&p);
        #[cfg(not(target_family = "wasm"))]
        vm.enable_jit();
        let mut output = std::io::stdout().lock();
        let mut source = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            if source
                .by_ref()
                .take(65537)
                .read_until(b'\n', &mut line)
                .map_err(err)?
                == 0
            {
                break;
            }
            if line.len() > 65536 {
                return Err("session request exceeds 64 KiB".into());
            }
            let (base, fun, input): (String, String, Json) =
                serde_json::from_slice(&line).map_err(err)?;
            let (revision, text) = db::snapshot(file, &base).map_err(err)?;
            let data = Data::new(format!("{file}@{revision}"), db::parse(&text).map_err(err)?);
            let args = vec![Value::Graph(Rc::new(data)), decode(input)?];
            let (actual, new_blocks) = vm.call(&fun, args.clone()).map_err(err)?;
            let value = encode(actual)?;
            if check && encode(offline_call(&p, &fun, args).map_err(err)?)? != value {
                return Err("VM disagreement".into());
            }
            writeln!(
                output,
                "{}",
                json!({"revision":revision,"value":value,"newBlocks":new_blocks,"checked":check})
            )
            .map_err(err)?;
            output.flush().map_err(err)?;
        }
        return Ok(true);
    }
    if let [op, file, start, limit, idle, path, f, initial] = args.as_slice()
        && op == "follow"
    {
        use std::io::Write;
        use std::time::{Duration, Instant};
        let mut rev = start.parse::<u64>().map_err(err)?;
        let count = limit.parse::<u32>().map_err(err)?;
        let wait = Duration::from_millis(idle.parse::<u64>().map_err(err)?);
        if rev == 0 || count == 0 {
            return Err("expected positive start and limit".into());
        }
        let p = link(path)?;
        let mut state = serde_json::from_str(initial).map_err(err)?;
        let mut out = std::io::stdout().lock();
        for _ in 0..count {
            let began = Instant::now();
            loop {
                match db::head(file) {
                    Ok(head) if head >= rev => break,
                    Err(e) if !e.to_string().contains("already open") => return Err(err(e)),
                    _ => (),
                }
                if began.elapsed() >= wait {
                    return Ok(true);
                }
                thread::sleep(Duration::from_millis(50));
            }
            let (_, text) = db::snapshot(file, &rev.to_string()).map_err(err)?;
            let data = Data::new(format!("{file}@{rev}"), db::parse(&text).map_err(err)?);
            let step = encode(
                offline_call(
                    &p,
                    f,
                    vec![
                        Value::Graph(Rc::new(data)),
                        Value::Integer(rev.try_into().map_err(err)?),
                        decode(state)?,
                    ],
                )
                .map_err(err)?,
            )?;
            state = step.get("state").ok_or("missing state")?.clone();
            decode(state.clone())?;
            let value = step.get("value").ok_or("missing value")?;
            let stop = step
                .get("stop")
                .map(|v| v.as_bool().ok_or("expected Boolean stop"))
                .transpose()?
                .unwrap_or(false);
            rev += 1;
            writeln!(
                out,
                "{}",
                json!({"next":rev,"state":state,"value":value,"stop":stop})
            )
            .map_err(err)?;
            out.flush().map_err(err)?;
            if stop {
                break;
            }
        }
        return Ok(true);
    }
    if let [op, file, base, axis, term, path, f, input] = args.as_slice()
        && matches!(op.as_str(), "slice" | "decide")
    {
        let (rev, ds) = db::slice(file, base, axis, term).map_err(err)?;
        let n = ds.triple_count();
        let mut out = evaluate(
            &link(path)?,
            file,
            Data::new(format!("{file}@{rev}/{axis}/{term}"), ds),
            rev,
            f,
            serde_json::from_str(input).map_err(err)?,
            op == "decide",
            None,
            Some((axis, term)),
        )?;
        out["matched"] = json!(n);
        println!("{out}");
        return Ok(true);
    }
    if let [mode, file, path, port, token] = args.as_slice()
        && mode == "serve"
    {
        return serve(file, path, port.parse().map_err(|_| "invalid port")?, token);
    }
    if let [mode, file, start, end, path, fun] = args.as_slice()
        && mode == "replay"
    {
        return replay(
            file,
            start.parse().map_err(|_| "invalid start")?,
            end,
            path,
            fun,
        );
    }
    if let [mode, file, start, end, path, fun, workers] = args.as_slice()
        && mode == "watch"
    {
        return watch(
            file,
            start.parse().map_err(|_| "invalid start")?,
            end,
            path,
            fun,
            workers.parse().map_err(|_| "invalid workers")?,
        );
    }
    let [mode, file, base, path, f, input] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let write = match mode.as_str() {
        "read" => false,
        "write" => true,
        _ => return Err("expected read or write".into()),
    };
    let result = invoke(
        &link(path)?,
        file,
        base,
        f,
        serde_json::from_str(input).map_err(err)?,
        write,
        None,
    )?;
    println!("{result}");
    Ok(true)
}

fn watch(file: &str, start: u64, end: &str, path: &str, fun: &str, workers: usize) -> Result<bool> {
    use std::io::Write;
    if !(1..=16).contains(&workers) {
        return Err("expected 1..16 workers".into());
    }
    let end = db::snapshot(file, end).map_err(err)?.0;
    if start == 0 || start > end {
        return Err("invalid revision interval".into());
    }
    let source = std::fs::read_to_string(path).map_err(err)?;
    let mut previous = None;
    let mut revisions = start..=end;
    let mut out = std::io::stdout().lock();
    loop {
        let mut batch = vec![];
        for rev in revisions.by_ref().take(workers) {
            let (_, text) = db::snapshot(file, &rev.to_string()).map_err(err)?;
            batch.push((rev, text));
        }
        if batch.is_empty() {
            return Ok(true);
        }
        let results = thread::scope(|scope| -> Result<Vec<_>> {
            let mut jobs = vec![];
            for (rev, text) in batch {
                let src = ebo_modules::Source::new(path, source.clone());
                jobs.push(
                    thread::Builder::new()
                        .stack_size(32 << 20)
                        .spawn_scoped(scope, move || -> Result<_> {
                            let p = ebo_modules::Program::link(src, |_, _| {
                                Err("watch requires a standalone module".into())
                            })
                            .map_err(err)?;
                            let data =
                                Data::new(format!("{file}@{rev}"), db::parse(&text).map_err(err)?);
                            let result = offline_call(
                                &p,
                                fun,
                                vec![
                                    Value::Graph(Rc::new(data)),
                                    Value::Integer(i64::try_from(rev).map_err(err)?),
                                ],
                            )
                            .map_err(err)?;
                            Ok((rev, encode(result)?))
                        })
                        .map_err(err)?,
                );
            }
            jobs.into_iter()
                .map(|j| j.join().map_err(|_| "worker failed")?)
                .collect()
        })?;
        for (revision, value) in results {
            let changed = previous.as_ref() != Some(&value);
            writeln!(
                out,
                "{}",
                json!({"revision":revision,"value":value,"changed":changed})
            )
            .map_err(err)?;
            previous = Some(value);
        }
        out.flush().map_err(err)?;
    }
}

fn replay(file: &str, start: u64, end: &str, path: &str, fun: &str) -> Result<bool> {
    let p = link(path)?;
    let mut vm = ebo_runtime::program::vm::Prepared::new(&p);
    #[cfg(not(target_family = "wasm"))]
    vm.enable_jit();
    let end = db::snapshot(file, end).map_err(err)?.0;
    if start == 0 || start > end {
        return Err("invalid revision interval".into());
    }
    for rev in start..=end {
        let (_, text) = db::snapshot(file, &rev.to_string()).map_err(err)?;
        let data = Data::new(format!("{file}@{rev}"), db::parse(&text).map_err(err)?);
        let args = vec![
            Value::Graph(Rc::new(data)),
            Value::Integer(i64::try_from(rev).map_err(err)?),
        ];
        let reference = encode(offline_call(&p, fun, args.clone()).map_err(err)?)?;
        let (actual, compiled) = vm.call(fun, args).map_err(err)?;
        let value = encode(actual)?;
        if value != reference {
            return Err(format!("VM disagreement at revision {rev}"));
        }
        println!(
            "{}",
            json!({"revision":rev,"value":value,"newBlocks":compiled})
        );
    }
    Ok(true)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Principal {
    name: String,
    token: String,
    routes: Vec<String>,
    #[serde(default)]
    database: Option<String>,
}

fn serve(file: &str, path: &str, port: u16, token: &str) -> Result<bool> {
    let p = link(path)?;
    let routes = crate::app::call(&p, "routes", vec![])?;
    let routes = routes.as_array().ok_or("expected routes list")?;
    let mut table = BTreeMap::new();
    for route in routes {
        let method = route["method"].as_str().ok_or("missing method")?;
        let path = route["path"].as_str().ok_or("missing path")?;
        let handler = route["handler"].as_str().ok_or("missing handler")?;
        if !matches!(method, "GET" | "POST")
            || !path.starts_with('/')
            || table
                .insert(format!("{method} {path}"), handler.to_owned())
                .is_some()
        {
            return Err("invalid or duplicate route".into());
        }
    }
    let root = std::fs::canonicalize(token).map_err(err)?;
    let root = root.parent().ok_or("invalid policy location")?;
    let token = std::fs::read_to_string(token).map_err(err)?;
    let token = token.trim();
    let mut auth = BTreeMap::new();
    let users: Vec<Principal> = if let Some(config) = token.strip_prefix("ebo-access-v1\n") {
        serde_json::from_str(config).map_err(|_| "invalid access policy")?
    } else {
        vec![Principal {
            name: String::new(),
            token: token.to_owned(),
            database: None,
            routes: table.keys().cloned().collect(),
        }]
    };
    if users.is_empty() {
        return Err("empty access policy".into());
    }
    let mut databases = BTreeMap::new();
    for user in users {
        let db = if let Some(name) = user.database {
            if std::path::Path::new(&name)
                .file_name()
                .and_then(|s| s.to_str())
                != Some(&name)
            {
                return Err("expected sibling database".into());
            }
            let path = root.join(&name).canonicalize().map_err(err)?;
            if path.parent() != Some(root) {
                return Err("database outside policy root".into());
            }
            path.to_str().ok_or("invalid database name")?.to_owned()
        } else {
            file.to_string()
        };
        db::head(&db).map_err(err)?;
        databases.insert(user.name.clone(), db);
        if (token.starts_with("ebo-access-v1\n") && user.name.is_empty())
            || user.token.len() < 32
            || !user.token.bytes().all(|b| b.is_ascii_graphic())
            || user.routes.iter().any(|r| !table.contains_key(r))
            || auth
                .values()
                .any(|(n, _): &(String, Vec<String>)| n == &user.name)
            || auth
                .insert(format!("Bearer {}", user.token), (user.name, user.routes))
                .is_some()
        {
            return Err("invalid principal, credential or route".into());
        }
    }

    let server = Server::http(("127.0.0.1", port)).map_err(err)?;
    let addr = server.server_addr().to_string();
    eprintln!("http://{addr}");
    // Each request gets a thread for its socket, because reading a body, sending
    // a reply and discarding an unread body can all wait on the client. Programs
    // are not Send, so this thread alone evaluates and commits, one job at a time.
    // The threads are detached so that a panic here still ends the process.
    let (jobs, queue) = mpsc::channel::<Job>();
    let gate = Arc::new(Gate { table, addr, auth });
    thread::spawn(move || {
        for req in server.incoming_requests() {
            // Bound the application threads even if peers stall body reads.
            while Arc::strong_count(&gate) > 64 {
                thread::sleep(std::time::Duration::from_millis(10));
            }
            let (gate, jobs) = (gate.clone(), jobs.clone());
            let work = move || gate.answer(req, &jobs);
            if let Err(error) = thread::Builder::new().spawn(work) {
                eprintln!("request dropped: {error}")
            }
        }
    });
    for job in queue {
        let file = &databases[&job.principal];
        let result = match &job.write {
            None => invoke(&p, file, "head", &job.handler, json!({}), false, None).map_err(|_| 500),
            Some((id, rev, input)) => invoke(
                &p,
                file,
                &rev.to_string(),
                &job.handler,
                input.clone(),
                true,
                Some(id),
            )
            .map_err(|e| match e.as_str() {
                "stale revision" | "unknown revision" => 412,
                "request identity conflict" => 409,
                _ => 422,
            }),
        };
        let _ = job.reply.send(result);
    }
    Ok(true)
}

type Reply = std::result::Result<Json, u16>;
struct Job {
    principal: String,
    handler: String,
    /// Idempotency key, expected revision and input. Reads have none.
    write: Option<(String, u64, Json)>,
    reply: mpsc::Sender<Reply>,
}

/// What a request must match before it can queue a job.
struct Gate {
    /// Handlers by method and path, such as `GET /stock`.
    table: BTreeMap<String, String>,
    addr: String,
    auth: BTreeMap<String, (String, Vec<String>)>,
}
impl Gate {
    /// Check a request and read its body in full before queueing any work.
    fn accept(&self, req: &mut Request, jobs: &mpsc::Sender<Job>) -> Reply {
        let header = |name: &'static str| {
            req.headers()
                .iter()
                .find(|h| h.field.equiv(name))
                .map(|h| h.value.as_str())
        };
        if header("Host") != Some(self.addr.as_str())
            || req
                .headers()
                .iter()
                .filter(|h| h.field.equiv("Authorization"))
                .count()
                != 1
        {
            return Err(403);
        }
        let (name, allowed) = self
            .auth
            .get(header("Authorization").ok_or(403u16)?)
            .ok_or(403u16)?;
        let route = format!("{} {}", req.method(), req.url());
        let handler = self
            .table
            .get(&format!("{} {}", req.method(), req.url()))
            .ok_or(404u16)?
            .clone();
        if !allowed.contains(&route) {
            return Err(403);
        }
        let write = if req.method() == &Method::Get {
            None
        } else {
            let id = header("Idempotency-Key")
                .filter(|x| !x.is_empty() && x.len() <= 128)
                .ok_or(400u16)?
                .to_owned();
            let id = if name.is_empty() {
                id
            } else {
                format!("\0{}", json!([name, id]))
            };
            let rev = header("If-Match")
                .and_then(|v| v.strip_prefix('"'))
                .and_then(|v| v.strip_suffix('"'))
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or(428u16)?;
            if header("Content-Type") != Some("application/json") {
                return Err(415);
            }
            let mut bytes = vec![];
            req.as_reader()
                .take(65537)
                .read_to_end(&mut bytes)
                .map_err(|_| 400u16)?;
            if bytes.len() > 65536 {
                return Err(413);
            }
            Some((id, rev, serde_json::from_slice(&bytes).map_err(|_| 400u16)?))
        };
        let (reply, result) = mpsc::channel();
        jobs.send(Job {
            principal: name.clone(),
            handler,
            write,
            reply,
        })
        .map_err(|_| 500u16)?;
        result.recv().map_err(|_| 500u16)?
    }

    fn answer(&self, mut req: Request, jobs: &mpsc::Sender<Job>) {
        let (status, body) = match self.accept(&mut req, jobs) {
            Ok(v) => (200, v),
            Err(code) => (code, json!({"status":code})),
        };
        let mut reply = Response::from_string(body.to_string())
            .with_status_code(status)
            .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
        if let Some(rev) = body["revision"].as_u64() {
            reply.add_header(Header::from_bytes("ETag", format!("\"{rev}\"")).unwrap());
        }
        if let Err(error) = req.respond(reply) {
            eprintln!("response failed: {error}")
        }
    }
}
