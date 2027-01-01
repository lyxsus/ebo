//! The DevTools pipe uses NUL-terminated JSON, with requests on descriptor
//! 3 and replies on 4. No listening socket or reusable user profile.
use super::{BrowserResult, Engine};
use ebo_host::ChildGuard;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub struct Pipe {
    child: ChildGuard,
    _home: tempfile::TempDir,
    stream: BufReader<UnixStream>,
    id: u64,
    pub deadline: Instant,
    pub session: Option<String>,
    pub document: Option<(String, String)>,
    pub loaded: bool,
    pub navigated: bool,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // A hung renderer can outlive its parent. Kill the private process
        // group while the leader is still ours, then ChildGuard reaps it.
        if matches!(self.child.0.try_wait(), Ok(Some(_))) {
            return;
        }
        // SAFETY: process_group(0) made the child its own group leader and
        // the child has not been reaped, so this id cannot have been reused.
        unsafe {
            libc::killpg(self.child.0.id() as i32, libc::SIGKILL);
        }
    }
}

fn transport(e: io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "Timeout",
        _ => "Transport",
    }
}

impl Pipe {
    pub fn open(engine: Engine, origin: &str, deadline: Instant) -> BrowserResult<Self> {
        let key = match engine {
            Engine::Blood => "EBO_BLOOD",
            Engine::Chromium => "EBO_CHROMIUM",
        };
        let binary = env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("Unavailable")?;
        let home = tempfile::tempdir().map_err(transport)?;
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("TMPDIR", home.path())
            .env("LANG", "C.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        match engine {
            Engine::Blood => {
                // In token mode Blood additionally refuses local file reads.
                let mut token = [0; 32];
                getrandom::fill(&mut token).map_err(|_| "Unavailable")?;
                cmd.env("BLOOD_BROWSER_TOKEN", ebo_binary::digest(&token))
                    .args([
                        "serve",
                        "--cdp",
                        "--no-first-page",
                        "--allow-origin",
                        origin,
                    ]);
            }
            Engine::Chromium => {
                cmd.args([
                    "--headless",
                    "--disable-background-networking",
                    "--disable-extensions",
                    "--disable-sync",
                    "--no-first-run",
                    "--no-proxy-server",
                    "--host-resolver-rules=MAP * ~NOTFOUND",
                    "--disable-dev-shm-usage",
                ]);
            }
        }
        cmd.arg("--remote-debugging-pipe")
            .arg(format!("--user-data-dir={}", home.path().display()));
        let (socket, peer) = UnixStream::pair().map_err(transport)?;
        let fd = peer.as_raw_fd();
        // SAFETY: the peer is live through spawn. Only async-signal-safe
        // descriptor operations occur in the forked child. Copy above 4
        // first so even a peer at 3 or 4 loses its close-on-exec flag.
        unsafe {
            cmd.pre_exec(move || {
                let copy = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 5);
                if copy < 0 || libc::dup2(copy, 3) < 0 || libc::dup2(copy, 4) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(Self {
            child: ChildGuard(cmd.spawn().map_err(|_| "Unavailable")?),
            _home: home,
            stream: BufReader::new(socket),
            deadline,
            id: 0,
            session: None,
            document: None,
            loaded: false,
            navigated: false,
        })
    }

    pub fn close(&mut self) -> BrowserResult<()> {
        self.send("Browser.close", json!({}))?;
        let end = self
            .deadline
            .min(Instant::now() + Duration::from_millis(250));
        while Instant::now() < end {
            if self.child.0.try_wait().map_err(transport)?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // Drop also handles an engine that ignores Browser.close.
        Ok(())
    }

    pub fn left(&self) -> BrowserResult<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|time| !time.is_zero())
            .ok_or("Timeout")
    }

    pub fn send(&mut self, method: &str, params: Value) -> BrowserResult<u64> {
        self.id += 1;
        let mut msg = json!({"id":self.id, "method":method, "params":params});
        if let Some(session) = &self.session {
            msg["sessionId"] = json!(session);
        }
        let mut bytes = msg.to_string().into_bytes();
        bytes.push(0);
        let mut pending = bytes.as_slice();
        while !pending.is_empty() {
            self.stream
                .get_ref()
                .set_write_timeout(Some(self.left()?))
                .map_err(transport)?;
            let n = self.stream.get_ref().write(pending).map_err(transport)?;
            if n == 0 {
                return Err("Transport");
            }
            pending = &pending[n..];
        }
        Ok(self.id)
    }

    fn frame(&mut self) -> BrowserResult<Value> {
        let mut bytes = Vec::new();
        loop {
            self.stream
                .get_ref()
                .set_read_timeout(Some(self.left()?))
                .map_err(transport)?;
            let chunk = self.stream.fill_buf().map_err(transport)?;
            if chunk.is_empty() {
                return Err("Transport");
            }
            let end = chunk.iter().position(|b| *b == 0);
            let n = end.unwrap_or(chunk.len());
            if bytes.len() + n > 8 << 20 {
                return Err("Limit");
            }
            bytes.extend_from_slice(&chunk[..n]);
            self.stream.consume(n + usize::from(end.is_some()));
            if end.is_some() {
                return serde_json::from_slice(&bytes).map_err(|_| "Transport");
            }
        }
    }

    // Exactly one top-level GET per page can be fulfilled from approved
    // bytes. A second navigation, subresource or POST is never continued.
    fn route(&mut self, p: &Value) -> BrowserResult<()> {
        let id = &p["requestId"];
        if let Some((url, _)) = &self.document
            && p["resourceType"] == "Document"
            && p["request"]["method"] == "GET"
            && p["request"]["url"] == *url
        {
            let (_, body) = self.document.take().unwrap();
            let policy = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; sandbox allow-scripts";
            self.send(
                "Fetch.fulfillRequest",
                json!({
                    "requestId":id, "responseCode":200, "body":body,
                    "responseHeaders":[
                        {"name":"Content-Type","value":"text/html; charset=utf-8"},
                        {"name":"Content-Security-Policy","value":policy}
                    ]
                }),
            )?;
        } else {
            self.send(
                "Fetch.failRequest",
                json!({"requestId":id,"errorReason":"BlockedByClient"}),
            )?;
            if p["resourceType"] == "Document" {
                return Err("NavigationDenied");
            }
        }
        Ok(())
    }

    pub fn receive(&mut self) -> BrowserResult<Value> {
        let msg = self.frame()?;
        if msg.get("error").is_some() {
            return Err(if msg["error"]["code"] == -32601 {
                "Unsupported"
            } else {
                "Protocol"
            });
        }
        if self.session.as_deref() == msg["sessionId"].as_str() {
            match msg["method"].as_str() {
                Some("Fetch.requestPaused") => self.route(&msg["params"])?,
                Some("Page.frameNavigated") if self.navigated => return Err("NavigationDenied"),
                Some("Page.frameNavigated") => self.navigated = true,
                Some("Page.loadEventFired") if self.navigated => self.loaded = true,
                Some("Page.navigatedWithinDocument" | "Page.windowOpen") => {
                    return Err("NavigationDenied");
                }
                _ => {}
            }
        }
        Ok(msg)
    }

    pub fn call(&mut self, method: &str, params: Value) -> BrowserResult<Value> {
        let id = self.send(method, params)?;
        loop {
            let mut msg = self.receive()?;
            if msg["id"] == id {
                return Ok(msg["result"].take());
            }
        }
    }
}
