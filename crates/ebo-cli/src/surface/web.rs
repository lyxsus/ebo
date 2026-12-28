use super::*;
#[path = "ports.rs"]
mod ports;
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use tiny_http::{Header, Method, Request, Response, Server};
fn send(req: Request, status: u16, mime: &str, body: Vec<u8>) {
    let _ = req.respond(
        Response::from_data(body)
            .with_status_code(status)
            .with_header(Header::from_bytes("Content-Type", mime).unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()),
    );
}
fn header<'a>(req: &'a Request, k: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(k))
        .map(|h| h.value.as_str())
}
struct Session {
    local: Value,
    serial: u64,
    revision: usize,
    entry: String,
}
fn events(req: Request, rev: Arc<AtomicUsize>, listeners: Arc<AtomicUsize>) {
    if listeners.load(Ordering::Relaxed) >= 64 {
        return send(req, 503, "text/plain", vec![]);
    }
    listeners.fetch_add(1, Ordering::Relaxed);
    thread::spawn(move || {
        let mut out = req.into_writer();
        let mut prev = 0;
        let mut idle = 0;
        let headers = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
        if out.write_all(headers).is_ok() {
            loop {
                let r = rev.load(Ordering::Acquire);
                if r != prev || idle >= 100 {
                    let msg = if r == prev {
                        ": heartbeat\n\n".to_string()
                    } else {
                        format!("data: {{\"revision\":{r}}}\n\n")
                    };
                    if out
                        .write_all(msg.as_bytes())
                        .and_then(|_| out.flush())
                        .is_err()
                    {
                        break;
                    }
                    prev = r;
                    idle = 0;
                }
                idle += 1;
                thread::sleep(Duration::from_millis(100))
            }
        }
        listeners.fetch_sub(1, Ordering::Relaxed);
    });
}
pub(super) fn serve(call: &mut Caller<'_>, mut data: Value, port: u16, dir: &str) -> Result<bool> {
    let mut assets = HashMap::new();
    for (name, mime) in [
        ("index.html", "text/html"),
        ("base.css", "text/css"),
        ("target.js", "text/javascript"),
        ("renderer.js", "text/javascript"),
    ] {
        if name == "renderer.js" && !Path::new(dir).join(name).exists() {
            continue;
        }
        assets.insert(
            if name == "index.html" {
                "/".into()
            } else {
                format!("/{name}")
            },
            (mime, fs::read(Path::new(dir).join(name)).map_err(err)?),
        );
    }
    let server = Server::http(("127.0.0.1", port)).map_err(err)?;
    let addr = server.server_addr().to_string();
    let origin = format!("http://{addr}");
    let rev = Arc::new(AtomicUsize::new(1));
    let listeners = Arc::new(AtomicUsize::new(0));
    let mut sessions = HashMap::<String, Session>::new();
    let files = matches!(&data,Value::Record(r) if matches!(r.get("acceptUploads"),Some(Value::Bool(true))))
        && std::env::var("EBO_SURFACE_FILES").as_deref() != Ok("0");
    let vault = artifacts::Vault::default();
    let active = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    println!("{origin}/");
    for mut req in server.incoming_requests() {
        if header(&req, "Host") != Some(&addr) {
            send(req, 403, "text/plain", vec![]);
            continue;
        }
        if req.method() == &Method::Get {
            if files && let Some(id) = req.url().strip_prefix("/original/").map(str::to_owned) {
                artifacts::download(req, &vault, &id);
                continue;
            }
            if let Some((mime, asset)) = assets.get(req.url()) {
                send(req, 200, mime, asset.clone());
                continue;
            }
            match req.url() {
                "/events/live" => events(req, rev.clone(), listeners.clone()),
                "/revision" => send(
                    req,
                    200,
                    "text/plain",
                    rev.load(Ordering::Acquire).to_string().into_bytes(),
                ),
                _ => send(req, 404, "text/plain", vec![]),
            }
            continue;
        }
        if files
            && req.method() == &Method::Post
            && header(&req, "Origin") == Some(&origin)
            && matches!(req.url(), "/ingest" | "/illustrate" | "/read-local")
        {
            let owner = header(&req, "X-Session").unwrap_or("").to_owned();
            if !sessions.get(&owner).is_some_and(|s| s.entry == "browser") {
                send(req, 403, "text/plain", vec![]);
            } else if req.url() == "/ingest" {
                ports::upload(req, vault.clone(), owner, active.clone());
            } else if req.url() == "/read-local" {
                ports::read_local(req, vault.clone(), owner);
            } else if illustration::configured() {
                ports::illustrate(req, vault.clone(), owner, calls.clone());
            } else {
                send(req, 403, "text/plain", vec![])
            }
            continue;
        }
        if req.method() != &Method::Post
            || header(&req, "Origin") != Some(&origin)
            || !matches!(req.url(), "/keys" | "/step")
        {
            send(req, 403, "text/plain", vec![]);
            continue;
        }
        let entry = if req.url() == "/keys" {
            "terminal"
        } else {
            "browser"
        };
        let answer = (|| -> Result<Vec<u8>> {
            let mut input = Vec::new();
            req.as_reader()
                .take(131073)
                .read_to_end(&mut input)
                .map_err(err)?;
            if input.len() > 131072 {
                return Err("request too large".into());
            }
            let body: Json = serde_json::from_slice(&input).map_err(err)?;
            let mut event = body["event"].clone();
            let current = rev.load(Ordering::Acquire);
            let mut id = body["session"].as_str().unwrap_or("").to_owned();
            let (local, prior, serial) = if id.is_empty() {
                if event["kind"] != "start" {
                    return Err("start required".into());
                }
                let mut key = [0u8; 16];
                fs::File::open("/dev/urandom")
                    .and_then(|mut f| f.read_exact(&mut key))
                    .map_err(err)?;
                id = format!("{:032x}", u128::from_be_bytes(key));
                (Value::Null, current, 0)
            } else {
                let s = sessions.get(&id).ok_or("session expired")?;
                if entry != s.entry || body["serial"] != s.serial || event["kind"] == "start" {
                    return Err("out of order".into());
                }
                (s.local.clone(), s.revision, s.serial)
            };
            if !event.is_object() {
                return Err("invalid event".into());
            }
            event["revision"] = json!(current);
            event["base"] = json!(prior);
            if files && entry == "browser" {
                event["illustrator"] = json!(illustration::configured());
                event["reader"] = json!(reading::configured());
                if matches!(
                    event["kind"].as_str(),
                    Some("stage" | "illustrated" | "interpreted")
                ) {
                    let store = vault.lock().unwrap();
                    let b = store
                        .get(event["arg"].as_str().unwrap_or(""))
                        .filter(|b| b.owner == id && !b.shared)
                        .ok_or("unknown artifact")?;
                    event["values"] = if event["kind"] == "stage" {
                        b.facts.clone()
                    } else if event["kind"] == "interpreted" {
                        b.reading.clone().ok_or("missing reading")?
                    } else {
                        b.illustration.clone().ok_or("missing graph")?
                    };
                }
            }
            let (next, state, mut frame) = invoke(call, entry, &data, &local, event)?;
            let changed = app::encode(next.clone())? != app::encode(data.clone())?;
            if changed && current != prior {
                return Err("stale writer".into());
            }
            let version = current + usize::from(changed);
            frame["session"] = json!(id);
            frame["serial"] = json!(serial + 1);
            frame["revision"] = json!(version);
            frame["channel"] = json!("live");
            let bytes = serde_json::to_vec(&frame).map_err(err)?;
            if sessions.len() >= 128 && !sessions.contains_key(&id) {
                return Err("session limit".into());
            }
            if files && entry == "browser" {
                let mut store = vault.lock().unwrap();
                if changed && let Some(key) = frame["retain"].as_str().filter(|s| !s.is_empty()) {
                    store
                        .get_mut(key)
                        .filter(|b| b.owner == id)
                        .ok_or("file expired")?
                        .shared = true;
                }
                if let Some(key) = frame["release"].as_str()
                    && store.get(key).is_some_and(|b| b.owner == id && !b.shared)
                {
                    store.remove(key);
                }
            }
            sessions.insert(
                id,
                Session {
                    local: state,
                    serial: serial + 1,
                    revision: version,
                    entry: entry.to_string(),
                },
            );
            data = next;
            rev.store(version, Ordering::Release);
            Ok(bytes)
        })();
        match answer {
            Ok(bytes) => send(req, 200, "application/json", bytes),
            Err(e) => {
                eprintln!("refusal: {e}");
                send(req, 409, "application/json", b"{}".to_vec())
            }
        }
    }
    Ok(true)
}
