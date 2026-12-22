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
    program: Vec<String>,
    request: Option<Request>,
    state: Value,
    view: Value,
}
struct Store {
    _lock: File,
    dir: PathBuf,
    p: Program,
    history: Vec<Revision>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Store {
    fn open(path: &str, dir: PathBuf) -> Result<Self> {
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
            if row.program != program {
                return Err("program revision changed".into());
            }
            s.history.push(row);
        }
        if s.history.is_empty() {
            let state = call(&s.p, "initial", vec![])?;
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
        let view = call(&self.p, "view", vec![state.clone()])?;
        let row = Revision {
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
        let mut outcome = call(&self.p, "update", vec![prev.state.clone(), r.event.clone()])?;
        if outcome["tag"] != "Ok" {
            return Err(format!("rejected: {}", outcome["value"]));
        }
        let next = outcome.get_mut("value").ok_or("missing state")?.take();
        self.commit(prev.program.clone(), Some(r), next)?;
        Ok(self.receipt(last + 1))
    }
}
pub fn run(args: Vec<String>, serve: bool) -> Result<bool> {
    let [path, dir, rest @ ..] = args.as_slice() else {
        return Err("expected state FILE DIR [JSON] or serve FILE DIR PORT".into());
    };
    if rest.len() > 1 || (serve && rest.is_empty()) {
        return Err("invalid argument count".into());
    }
    let mut s = Store::open(path, dir.into())?;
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
        let result =
            if r.url() != "/" || header("Host") != Some(&addr) || header("Origin").is_some() {
                Err("local client required".into())
            } else if *r.method() == Method::Get {
                s.execute(None)
            } else if *r.method() == Method::Post
                && header("Content-Type") == Some("application/json")
            {
                let mut data = String::new();
                match r.as_reader().take(1048577).read_to_string(&mut data) {
                    Ok(n) if n <= 1048576 => s.execute(Some(&data)),
                    _ => Err("invalid or oversized body".into()),
                }
            } else {
                Err("expected GET or JSON POST".into())
            };
        let (status, body) = match result {
            Ok(v) => (200, v),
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
