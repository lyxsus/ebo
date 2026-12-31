//! One private HTTP/1.1 fixture shared by the CLI and isolated replay.
//! Count accepted sockets independently from requests on those sockets.
use super::*;
use std::{
    io::{BufRead, BufReader},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const LIMIT: usize = 64 << 20;

#[derive(Default, Clone)]
pub(super) struct Recording {
    pub(super) requests: Vec<Value>,
    pub(super) connections: usize,
    error: Option<String>,
}

pub(super) struct Server {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    recording: Arc<Mutex<Recording>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Server {
    pub(super) fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let recording = Arc::new(Mutex::new(Recording::default()));
        let seen = recording.clone();
        let handle = thread::spawn(move || {
            thread::scope(|scope| {
                for result in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let stream = match result {
                        Ok(socket) => socket,
                        Err(e) => {
                            seen.lock().unwrap().error = Some(e.to_string());
                            break;
                        }
                    };
                    seen.lock().unwrap().connections += 1;
                    let shared = seen.clone();
                    scope.spawn(move || {
                        if let Err(error) = connection(stream, &shared) {
                            shared.lock().unwrap().error = Some(error.to_string());
                        }
                    });
                }
            });
        });
        Ok(Self {
            address,
            stopped,
            recording,
            thread: Some(handle),
        })
    }
    pub(super) fn url(&self) -> String {
        format!("http://{}", self.address)
    }
    pub(super) fn record(&self) -> Result<Recording> {
        let data = self.recording.lock().unwrap().clone();
        if let Some(error) = data.error {
            return Err(error.into());
        }
        Ok(data)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Wake accept() without counting a measurement.
        if TcpStream::connect(self.address).is_ok() {
            let _ = self.thread.take().unwrap().join();
        }
    }
}

fn connection(mut socket: TcpStream, seen: &Mutex<Recording>) -> Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    socket.set_nodelay(true)?;
    let mut input = BufReader::new(socket.try_clone()?);
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let method = words.next().ok_or("missing method")?;
        let target = words.next().ok_or("missing target")?;
        let mut fields = HashMap::new();
        loop {
            let mut field = String::new();
            input.read_line(&mut field)?;
            if field == "\r\n" {
                break;
            }
            let (name, value) = field.split_once(':').ok_or("invalid fixture header")?;
            fields.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        let size: usize = fields
            .get("content-length")
            .map(|s| s.parse())
            .transpose()?
            .unwrap_or(0);
        if size > LIMIT {
            return Err("fixture request too large".into());
        }
        let mut body = vec![0; size];
        input.read_exact(&mut body)?;
        seen.lock().unwrap().requests.push(json!({
            "method":method,"target":target,"contentType":fields.get("content-type"),
            "accept":fields.get("accept"),"mark":fields.get("x-mark"),
            "bodyBytes":body.len(),"bodySHA":sha(&body)
        }));
        let (status, media, result) = match target.split('?').next().unwrap() {
            "/json" => (
                "201 Created",
                "application/json",
                serde_json::to_vec(&json!({
                    "received":serde_json::from_slice::<Value>(&body)?,"target":target
                }))?,
            ),
            "/binary" => ("200 OK", "application/octet-stream", payload(8192)),
            "/error" => (
                "418 I'm a Teapot",
                "application/json",
                br#"{"reason":"test refusal"}"#.to_vec(),
            ),
            "/oversized" => {
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                    LIMIT + 1
                )?;
                let block = [b'x'; 65536];
                for _ in 0..LIMIT / block.len() {
                    if let Err(error) = socket.write_all(&block) {
                        if matches!(
                            error.kind(),
                            io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                        ) {
                            return Ok(());
                        }
                        return Err(error.into());
                    }
                }
                let _ = socket.write_all(b"x");
                return Ok(());
            }
            _ => ("200 OK", "text/plain", b"ok".to_vec()),
        };
        write!(
            socket,
            "HTTP/1.1 {status}\r\nContent-Type: {media}\r\nContent-Length: {}\r\nX-Multi: first\r\nX-Multi: second\r\nX-Multi: first\r\n\r\n",
            result.len()
        )?;
        socket.write_all(&result)?;
        if fields
            .get("connection")
            .is_some_and(|s| s.eq_ignore_ascii_case("close"))
        {
            return Ok(());
        }
    }
}
