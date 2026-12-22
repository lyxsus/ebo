//! One granted, embedded Ebo computation. Only portable input and results
//! cross the thread boundary. The worker owns all VM and Metal state.
use super::*;
use serde_json::Value as Json;
use std::sync::{Arc, mpsc};

const TASK: &str = include_str!("../../../../../integration/http/depot.ebo");
const APP: &str = include_str!("../../../../../integration/http/depot-server.ebo");
// Include cold device initialization and Metal shader compilation.
const JOB_TIME: Duration = Duration::from_secs(15);

pub(super) fn app() -> io::Result<Program> {
    Program::link(Source::new("depot-server.ebo", APP), |_, path| match path {
        "./server.ebo" => Ok(Source::new("server.ebo", PROGRAM)),
        "./depot.ebo" => Ok(Source::new("depot.ebo", TASK)),
        _ => Err(format!("ungranted import {path}")),
    })
    .map_err(|e| io::Error::other(e.to_string()))
}

type Receipt = Result<Json, String>;
struct Job {
    input: String,
    reply: mpsc::Sender<Receipt>,
    // The single producer is the socket reactor. While this ticket is held,
    // it rejects further jobs even if the requesting peer has timed out.
    ticket: Arc<()>,
}
pub(super) struct Worker {
    tx: mpsc::SyncSender<Job>,
    ticket: Arc<()>,
}

impl Worker {
    pub(super) fn metal(after_tile: impl FnMut() + Send + 'static) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        std::thread::Builder::new()
            .name("ebo-metal".into())
            .stack_size(32 << 20)
            .spawn(move || {
                let program = match Program::link(Source::new("depot.ebo", TASK), |_, _| {
                    Err("ungranted import".into())
                }) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("worker link failed: {e}");
                        return;
                    }
                };
                let mut session = contract::Session::metal(&program, after_tile);
                for job in rx {
                    #[cfg(test)]
                    eprintln!("starting worker on {:?}", job.input);
                    let result = session.call("answer", vec![Value::String(job.input)]);
                    drop(job.ticket);
                    // A timeout discards this private reply. It cannot reach a new peer.
                    let _ = job.reply.send(result);
                }
            })?;
        Ok(Self {
            tx,
            ticket: Arc::new(()),
        })
    }
    fn submit(&self, input: String) -> Result<mpsc::Receiver<Receipt>, &'static str> {
        if Arc::strong_count(&self.ticket) > 1 {
            return Err("busy");
        }
        let (reply, answer) = mpsc::channel();
        self.tx
            .try_send(Job {
                input,
                reply,
                ticket: self.ticket.clone(),
            })
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => "busy",
                mpsc::TrySendError::Disconnected(_) => "failed",
            })?;
        Ok(answer)
    }
}

pub(super) struct Pending {
    state: Value,
    rx: mpsc::Receiver<Receipt>,
    deadline: Instant,
}

fn resume(p: &Program, state: Value, event: &str, data: Value) -> io::Result<Action> {
    match evaluate(p, "resume", vec![state, Value::String(event.into()), data])? {
        action @ (Action::WriteAndClose(_) | Action::Close) => Ok(action),
        _ => Err(io::Error::other("invalid job continuation")),
    }
}
pub(super) fn start(
    p: &Program,
    worker: Option<&Worker>,
    input: String,
    state: Value,
) -> io::Result<Action> {
    match worker.ok_or("failed").and_then(|w| w.submit(input)) {
        Ok(rx) => Ok(Action::Pending(Pending {
            rx,
            state,
            deadline: Instant::now() + JOB_TIME,
        })),
        Err(event) => resume(p, state, event, Value::Bool(false)),
    }
}
impl Pending {
    pub(super) fn poll(&self, p: &Program) -> io::Result<Option<Action>> {
        let (event, data) = if Instant::now() >= self.deadline {
            ("timeout", Value::Bool(false))
        } else {
            match self.rx.try_recv() {
                Ok(Ok(receipt)) => (
                    "ok",
                    ebo_runtime::program::decode(receipt).map_err(io::Error::other)?,
                ),
                Ok(Err(e)) => {
                    eprintln!("compute failed: {e}");
                    ("failed", Value::Bool(false))
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => ("failed", Value::Bool(false)),
            }
        };
        resume(p, self.state.clone(), event, data).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_status(action: Action, code: u16, body: &str) {
        let Action::WriteAndClose(bytes) = action else {
            panic!("expected response")
        };
        let reply = std::str::from_utf8(bytes.as_slice()).unwrap();
        assert!(reply.starts_with(&format!("HTTP/1.1 {code} ")), "{reply}");
        assert!(reply.ends_with(body), "{reply}");
    }

    #[test]
    fn job_failures_resume_only_the_requesting_connection() {
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(check_failures)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_failures() {
        let p = app().unwrap();
        let Action::Read(initial) = evaluate(&p, "start", vec![]).unwrap() else {
            panic!()
        };
        let Action::Compute(input, state) = evaluate(
            &p,
            "step",
            vec![
                initial,
                Value::String("bytes".into()),
                Value::Bytes(
                    b"GET /depot/a HTTP/1.1\r\nHost: localhost\r\n\r\n"
                        .to_vec()
                        .into(),
                ),
            ],
        )
        .unwrap() else {
            panic!()
        };
        let failed = r#"{"error":"compute failed"}"#;
        check_status(
            start(&p, None, input.clone(), state.clone()).unwrap(),
            503,
            failed,
        );
        let (tx, jobs) = mpsc::sync_channel(1);
        let worker = Worker {
            tx,
            ticket: Arc::new(()),
        };
        let Action::Pending(mut old) =
            start(&p, Some(&worker), input.clone(), state.clone()).unwrap()
        else {
            panic!()
        };
        let job = jobs.try_recv().unwrap();
        assert!(old.poll(&p).unwrap().is_none());
        old.deadline = Instant::now();
        check_status(
            old.poll(&p).unwrap().unwrap(),
            504,
            r#"{"error":"compute timeout"}"#,
        );
        drop(old);
        check_status(
            start(&p, Some(&worker), input.clone(), state.clone()).unwrap(),
            503,
            r#"{"error":"worker busy"}"#,
        );
        assert!(job.reply.send(Err("late".into())).is_err());
        drop(job);
        for error in [None, Some("device failed")] {
            let Action::Pending(current) =
                start(&p, Some(&worker), input.clone(), state.clone()).unwrap()
            else {
                panic!()
            };
            let job = jobs.try_recv().unwrap();
            assert!(current.poll(&p).unwrap().is_none());
            if let Some(msg) = error {
                job.reply.send(Err(msg.into())).unwrap();
            }
            drop(job);
            check_status(current.poll(&p).unwrap().unwrap(), 503, failed);
        }
        let wrong = ebo_runtime::program::decode(serde_json::json!({
            "value":{"depot":"a","items":2,"kinds":2}, "device":"metal", "tiles":2,"contractions":2
        }))
        .unwrap();
        check_status(
            resume(&p, state, "ok", wrong).unwrap(),
            500,
            r#"{"error":"reference mismatch"}"#,
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires real Metal hardware and loopback TCP"]
    fn pending_metal_job_allows_health_and_limits_admission() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (started, first_tile) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let server = std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(move || {
                let p = app().unwrap();
                let mut first = true;
                let worker = Worker::metal(move || {
                    if first {
                        first = false;
                        started.send(()).unwrap();
                        gate.recv_timeout(Duration::from_secs(4))
                            .expect("release second product");
                    }
                })
                .unwrap();
                reactor::run(&p, listener, 5, Some(&worker)).unwrap();
            })
            .unwrap();

        let request = |path: &str| {
            let wait = Some(JOB_TIME + WRITE_TIME);
            let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
            stream.set_read_timeout(wait).unwrap();
            stream.set_write_timeout(wait).unwrap();
            stream
                .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
                .unwrap();
            stream
        };
        let response = |mut stream: TcpStream, code: u16| {
            let mut wire = String::new();
            stream.read_to_string(&mut wire).unwrap();
            let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with(&format!("HTTP/1.1 {code} ")), "{wire}");
            assert!(
                headers
                    .lines()
                    .any(|h| h == format!("Content-Length: {}", body.len()))
            );
            eprintln!("{code} {}", body.trim());
            body.to_owned()
        };
        let a = request("/depot/a");
        if let Err(e) = first_tile.recv_timeout(JOB_TIME + Duration::from_secs(1)) {
            let mut partial = [0; 512];
            let n = a.peek(&mut partial).unwrap_or_default();
            panic!(
                "expected a Metal tile ({e:?}), received {}",
                String::from_utf8_lossy(&partial[..n])
            );
        }
        eprintln!("first Metal tile complete, holding job before second contraction");
        assert_eq!(response(request("/health"), 200), "ok\n");
        assert_eq!(
            response(request("/depot/b"), 503),
            r#"{"error":"worker busy"}"#
        );
        assert_eq!(
            response(request("/depot/c"), 400),
            r#"{"error":"unknown depot"}"#
        );
        a.set_nonblocking(true).unwrap();
        assert_eq!(
            a.peek(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        a.set_nonblocking(false).unwrap();
        eprintln!("first reply still pending, releasing second contraction");
        release.send(()).unwrap();
        let verify = |key: &str, stream, items: u32, kinds: u32| {
            let actual: Json = serde_json::from_str(&response(stream, 200)).unwrap();
            assert_eq!(
                actual,
                serde_json::json!({"result":{"depot":key,"items":items,"kinds":kinds},
                "device":"metal", "contractions":2, "tiles":2, "checked":true})
            );
        };
        verify("a", a, 3, 2);
        verify("b", request("/depot/b"), 1, 1);
        server.join().unwrap();
    }
}
