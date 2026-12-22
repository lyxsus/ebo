use crate::app::{Result, call, link};
use ebo_modules::Program;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Read,
    path::PathBuf,
};
use tiny_http::{Header, Method, Response, Server};

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    base: usize,
    event: Value,
}
#[derive(Serialize, Deserialize)]
struct Revision {
    #[serde(default)]
    multi: bool,
    program: Vec<String>,
    request: Option<Request>,
    state: Value,
    view: Value,
}
struct Store {
    multi: bool,
    _lock: File,
    dir: PathBuf,
    p: Program,
    history: Vec<Revision>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Store {
    fn open(path: &str, dir: PathBuf, multi: bool) -> Result<Self> {
        let p = link(path)?;
        fs::create_dir_all(&dir).map_err(err)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("writer.lock"))
            .map_err(err)?;
        lock.try_lock().map_err(|_| "state directory busy")?;
        let mut s = Self {
            _lock: lock,
            multi,
            p,
            dir,
            history: vec![],
        };
        let program: Vec<_> = s.p.modules().iter().map(|m| m.digest.clone()).collect();
        let mut paths = vec![];
        for item in fs::read_dir(&s.dir).map_err(err)? {
            let path = item.map_err(err)?.path();
            if path.extension().is_some_and(|e| e == "json") {
                paths.push(path)
            }
        }
        paths.sort();
        for path in paths {
            if path != s.next() {
                return Err("noncontiguous revision history".into());
            }
            let row: Revision =
                serde_json::from_reader(File::open(path).map_err(err)?).map_err(err)?;
            if row.multi != multi {
                return Err("wrong store mode".into());
            }
            if row.program != program {
                return Err("program revision changed".into());
            }
            s.history.push(row);
        }
        if s.history.is_empty() {
            let state = if multi {
                json!({})
            } else {
                call(&s.p, "initial", vec![])?
            };
            s.commit(program, None, state)?;
        }
        Ok(s)
    }
    fn next(&self) -> PathBuf {
        self.dir.join(format!("{:020}.json", self.history.len()))
    }
    fn commit(
        &mut self,
        program: Vec<String>,
        request: Option<Request>,
        state: Value,
    ) -> Result<()> {
        let render = |v: &Value| call(&self.p, "view", vec![v.clone()]);
        let view = if self.multi {
            let mut views = json!({});
            for (k, v) in state.as_object().ok_or("invalid store")? {
                views[k] = render(v)?
            }
            views
        } else {
            render(&state)?
        };
        let row = Revision {
            multi: self.multi,
            program,
            request,
            state,
            view,
        };
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(err)?;
        serde_json::to_writer(&mut tmp, &row).map_err(err)?;
        tmp.as_file().sync_all().map_err(err)?;
        tmp.persist_noclobber(self.next()).map_err(err)?;
        self.history.push(row);
        #[cfg(unix)]
        File::open(&self.dir)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
        Ok(())
    }
    fn receipt(&self, i: usize) -> Value {
        json!({"revision":i,"view":self.history[i].view})
    }
    fn execute(&mut self, input: Option<&str>) -> Result<Value> {
        let last = self.history.len() - 1;
        let Some(text) = input else {
            return Ok(self.receipt(last));
        };
        let r: Request = serde_json::from_str(text).map_err(err)?;
        if r.id.is_empty() {
            return Err("empty request id".into());
        }
        for (i, row) in self.history.iter().enumerate() {
            if let Some(old) = &row.request
                && old.id == r.id
            {
                return if old == &r {
                    Ok(self.receipt(i))
                } else {
                    Err("id conflict".into())
                };
            }
        }
        if r.base != last {
            return Err("stale revision".into());
        }
        let prev = &self.history[last];
        let update = |state, event| -> Result<Value> {
            let mut outcome = call(&self.p, "update", vec![state, event])?;
            if outcome["tag"] != "Ok" {
                return Err(format!("rejected: {}", outcome["value"]));
            }
            Ok(outcome.get_mut("value").ok_or("missing state")?.take())
        };
        let next = if self.multi {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Operation {
                store: String,
                event: Value,
            }
            let ops: Vec<Operation> = serde_json::from_value(r.event.clone()).map_err(err)?;
            if ops.is_empty() {
                return Err("empty transaction".into());
            }
            let mut states = prev.state.clone();
            for op in ops {
                if op.store.is_empty() {
                    return Err("empty store key".into());
                }
                let old = match states.get(&op.store) {
                    Some(v) => v.clone(),
                    None => call(&self.p, "initial", vec![])?,
                };
                states[op.store] = update(old, op.event)?;
            }
            states
        } else {
            update(prev.state.clone(), r.event.clone())?
        };
        self.commit(prev.program.clone(), Some(r), next)?;
        Ok(self.receipt(last + 1))
    }
}
pub fn run(args: Vec<String>, serve: bool, multi: bool) -> Result<bool> {
    let [path, dir, rest @ ..] = args.as_slice() else {
        return Err("expected state FILE DIR [JSON] or serve FILE DIR PORT".into());
    };
    let users = match rest {
        [_, flag, file] if serve && flag == "--users" => {
            let table: std::collections::BTreeMap<String, String> =
                serde_json::from_slice(&fs::read(file).map_err(err)?)
                    .map_err(|_| "invalid users file")?;
            if table.is_empty()
                || table.iter().any(|(k, v)| {
                    k.len() < 32 || !k.bytes().all(|b| b.is_ascii_graphic()) || v.trim().is_empty()
                })
            {
                return Err("expected long bearer tokens mapped to actors".into());
            }
            Some(table)
        }
        _ => None,
    };
    if users.is_none() && (rest.len() > 1 || (serve && rest.is_empty())) {
        return Err("invalid argument count".into());
    }
    let mut s = Store::open(path, dir.into(), multi)?;
    let auth_marker = s.dir.join("authenticated");
    if auth_marker.try_exists().map_err(err)? {
        if users.is_none() && (serve || !rest.is_empty()) {
            return Err("authenticated journal requires --users for serving or edits".into());
        }
    } else if users.is_some() {
        if s.history.len() > 1 {
            return Err("start authenticated serving with a fresh journal".into());
        }
        File::create_new(auth_marker)
            .and_then(|f| f.sync_all())
            .map_err(err)?;
    }
    if !serve {
        println!("{}", s.execute(rest.first().map(String::as_str))?);
        return Ok(true);
    }
    let port = rest[0].parse::<u16>().map_err(err)?;
    let server = Server::http(("127.0.0.1", port)).map_err(err)?;
    let addr = server.server_addr().to_string();
    eprintln!("http://{addr}");
    for mut r in server.incoming_requests() {
        let header = |key: &'static str| {
            r.headers()
                .iter()
                .find(|h| h.field.equiv(key))
                .map(|h| h.value.as_str())
        };
        let actor = users.as_ref().and_then(|table| {
            header("Authorization")?
                .strip_prefix("Bearer ")
                .and_then(|key| table.get(key))
        });
        let since = r
            .url()
            .strip_prefix("/?from=")
            .and_then(|x| x.parse::<usize>().ok());
        let result = if users.is_some() && actor.is_none() {
            Err("unauthorized".into())
        } else if (r.url() != "/" && !(since.is_some() && *r.method() == Method::Get))
            || header("Host") != Some(&addr)
            || header("Origin").is_some()
        {
            Err("local client required".into())
        } else if *r.method() == Method::Get {
            if let Some(i) = since {
                if i > s.history.len() {
                    Err("unknown revision".into())
                } else {
                    Ok(json!(
                        (i..s.history.len())
                            .take(128)
                            .map(|n| s.receipt(n))
                            .collect::<Vec<_>>()
                    ))
                }
            } else {
                s.execute(None)
            }
        } else if *r.method() == Method::Post && header("Content-Type") == Some("application/json")
        {
            let mut data = String::new();
            match r.as_reader().take(1048577).read_to_string(&mut data) {
                Ok(n) if n <= 1048576 => (|| -> Result<Value> {
                    if let Some(actor) = actor {
                        let mut req: Request = serde_json::from_str(&data).map_err(err)?;
                        if req.id.is_empty() {
                            return Err("empty request id".into());
                        }
                        req.id = json!([actor, req.id]).to_string();
                        let event = req.event.as_object_mut().ok_or("expected event object")?;
                        if event.contains_key("actor") {
                            return Err("actor supplied by server".into());
                        }
                        event.insert("actor".into(), json!(actor));
                        data = serde_json::to_string(&req).map_err(err)?;
                    }
                    s.execute(Some(&data))
                })(),
                _ => Err("invalid or oversized body".into()),
            }
        } else {
            Err("expected GET or JSON POST".into())
        };
        let (status, body) = match result {
            Ok(v) => (200, v),
            Err(e) if e == "unauthorized" => (401, json!({"error":e})),
            Err(e) => (409, json!({"error":e})),
        };
        if let Err(e) = r.respond(
            Response::from_string(body.to_string())
                .with_status_code(status)
                .with_header(Header::from_bytes("Content-Type", "application/json").unwrap()),
        ) {
            eprintln!("response delivery failed: {e}")
        }
    }
    Ok(true)
}
pub fn subscribe(args: Vec<String>) -> Result<bool> {
    use std::io::Write;
    let [dir, from, opts @ ..] = args.as_slice() else {
        return Err("expected DIR FROM [--follow]".into());
    };
    let follow = match opts {
        [] => false,
        [x] if x == "--follow" => true,
        _ => return Err("invalid subscription".into()),
    };
    let mut cursor = from.parse::<usize>().map_err(err)?;
    let root = PathBuf::from(dir);
    let mut out = std::io::stdout().lock();
    loop {
        let mut pending = vec![];
        for item in fs::read_dir(&root).map_err(err)? {
            let path = item.map_err(err)?.path();
            if path.extension().is_some_and(|s| s == "json") {
                pending.push(path)
            }
        }
        pending.sort();
        if cursor > pending.len() {
            return Err("cursor past history".into());
        }
        for path in pending.into_iter().skip(cursor) {
            if path != root.join(format!("{cursor:020}.json")) {
                return Err("revision gap".into());
            }
            let rev: Revision =
                serde_json::from_reader(File::open(path).map_err(err)?).map_err(err)?;
            writeln!(out, "{}", json!({"revision":cursor,"view":rev.view})).map_err(err)?;
            out.flush().map_err(err)?;
            cursor += 1;
        }
        if !follow {
            return Ok(true);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
