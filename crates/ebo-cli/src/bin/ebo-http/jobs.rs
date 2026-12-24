//! Granted, embedded Ebo computations. Only portable input and results
//! cross the thread boundary. Each worker owns its VM and Metal state.
use super::*;
use ebo_runtime::program::{encode, vm::Prepared};
use serde_json::{Value as Json, json};
use std::sync::{Arc, Mutex, mpsc};

// Include cold device initialization and Metal shader compilation.
const JOB_TIME: Duration = Duration::from_secs(15);

type Text = (&'static str, &'static str);
type Receipt = Result<Json, String>;
/// Turns one validated input into a portable receipt on the worker's thread.
type Task<'a> = Box<dyn FnMut(String) -> Receipt + 'a>;
/// A connection program and the task module it hands to workers.
#[derive(Clone, Copy)]
pub(super) struct App {
    main: Text,
    task: Text,
    open: for<'a> fn(&'a Program, Device, Hook) -> Result<Task<'a>, String>,
}
pub(super) const DEPOT: App = App {
    main: (
        "depot-server.ebo",
        include_str!("../../../../../integration/http/depot-server.ebo"),
    ),
    task: (
        "depot.ebo",
        include_str!("../../../../../integration/http/depot.ebo"),
    ),
    open: depot,
};
pub(super) const TUNES: App = App {
    main: (
        "tunes-server.ebo",
        include_str!("../../../../../integration/http/tunes-server.ebo"),
    ),
    task: (
        "tunes.ebo",
        include_str!("../../../../../integration/http/tunes.ebo"),
    ),
    open: tunes,
};

impl App {
    pub(super) fn link(self) -> io::Result<Program> {
        Program::link(Source::new(self.main.0, self.main.1), |_, path| {
            [("server.ebo", PROGRAM), self.task]
                .into_iter()
                .find(|(name, _)| path.strip_prefix("./") == Some(name))
                .map(|(name, text)| Source::new(name, text))
                .ok_or_else(|| format!("ungranted import {path}"))
        })
        .map_err(|e| io::Error::other(e.to_string()))
    }
    fn link_task(self) -> Result<Program, String> {
        Program::link(Source::new(self.task.0, self.task.1), |_, _| {
            Err("ungranted import".into())
        })
        .map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Device {
    Cpu,
    Metal,
}
/// Runs on the worker after each completed device step.
pub(super) type Hook = Box<dyn FnMut() + Send>;

struct Job {
    input: String,
    reply: mpsc::Sender<Receipt>,
    // The single producer is the socket reactor. A held ticket counts
    // toward admission even if the requesting peer has timed out.
    ticket: Arc<()>,
}
pub(super) struct Pool {
    tx: mpsc::SyncSender<Job>,
    ticket: Arc<()>,
    limit: usize,
}

impl Pool {
    /// Start one worker per hook. At most `limit` jobs may run or wait.
    pub(super) fn start(
        app: App,
        device: Device,
        limit: usize,
        hooks: Vec<Hook>,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Job>(limit);
        let queue = Arc::new(Mutex::new(rx));
        let epoch = Instant::now();
        for (worker, hook) in hooks.into_iter().enumerate() {
            let queue = queue.clone();
            std::thread::Builder::new()
                .name(format!("ebo-http-{worker}"))
                .stack_size(32 << 20)
                .spawn(move || {
                    let program = match app.link_task() {
                        Ok(p) => p,
                        Err(e) => {
                            eprintln!("worker link failed: {e}");
                            return;
                        }
                    };
                    match (app.open)(&program, device, hook) {
                        Ok(task) => serve(task, &queue, worker, epoch),
                        Err(e) => eprintln!("worker start failed: {e}"),
                    }
                })?;
        }
        Ok(Self {
            tx,
            ticket: Arc::new(()),
            limit,
        })
    }
    fn submit(&self, input: String) -> Result<mpsc::Receiver<Receipt>, &'static str> {
        if Arc::strong_count(&self.ticket) > self.limit {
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

/// Keyed contractions. The hook runs after every tile.
fn depot(program: &Program, device: Device, mut after_tile: Hook) -> Result<Task<'_>, String> {
    let mut session = match device {
        Device::Metal => contract::Session::metal(program, after_tile),
        Device::Cpu => contract::Session::new(program, "cpu", move |[_, depth, _], a, b| {
            let counts = contract::reference_counts(a, b, depth);
            after_tile();
            Ok(counts)
        }),
    };
    Ok(Box::new(move |input| {
        session.call("answer", vec![Value::String(input.into())])
    }))
}

/// Dense products over a library that the worker builds once and keeps. The
/// hook runs after every answer.
fn tunes(program: &Program, device: Device, after: Hook) -> Result<Task<'_>, String> {
    search(program, "library", device, after)
}
fn search<'a>(
    program: &'a Program,
    library: &str,
    device: Device,
    mut after: Hook,
) -> Result<Task<'a>, String> {
    let mut vm = Prepared::new(program);
    vm.enable_jit();
    let name = match device {
        Device::Cpu => "cpu",
        Device::Metal => {
            vm.enable_dense_metal()?;
            "metal"
        }
    };
    let (library, _) = vm.call(library, vec![]).map_err(|e| e.to_string())?;
    Ok(Box::new(move |input| {
        let args = vec![library.clone(), Value::String(input.into())];
        let (value, _) = vm.call("answer", args).map_err(|e| e.to_string())?;
        after();
        Ok(json!({"value": encode(value)?, "device": name}))
    }))
}

fn serve(mut task: Task<'_>, queue: &Mutex<mpsc::Receiver<Job>>, worker: usize, epoch: Instant) {
    let now = || epoch.elapsed().as_millis() as u64;
    loop {
        // The lock covers only the wait for a job, never the work itself.
        let next = queue.lock().unwrap().recv();
        let Ok(job) = next else { return };
        #[cfg(test)]
        eprintln!("worker {worker} starts {:?}", job.input);
        let start = now();
        let mut result = task(job.input);
        if let Ok(receipt) = &mut result {
            receipt["worker"] = json!(worker);
            receipt["startMs"] = json!(start);
            receipt["endMs"] = json!(now());
        }
        drop(job.ticket);
        // A timeout discards this private reply. It cannot reach a new peer.
        let _ = job.reply.send(result);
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
    pool: Option<&Pool>,
    input: String,
    state: Value,
) -> io::Result<Action> {
    match pool.ok_or("failed").and_then(|p| p.submit(input)) {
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
        let p = DEPOT.link().unwrap();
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
                    ebo_binary::Bytes::from(
                        b"GET /depot/a HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec(),
                    )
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
        let worker = Pool {
            tx,
            ticket: Arc::new(()),
            limit: 1,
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
                let p = DEPOT.link().unwrap();
                let mut first = true;
                let hook: Hook = Box::new(move || {
                    if first {
                        first = false;
                        started.send(()).unwrap();
                        gate.recv_timeout(Duration::from_secs(4))
                            .expect("release second product");
                    }
                });
                let worker = Pool::start(DEPOT, Device::Metal, 1, vec![hook]).unwrap();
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

    #[test]
    fn tune_requests_run_at_the_same_time() {
        overlap(Device::Cpu);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires real Metal hardware and loopback TCP"]
    fn tune_requests_overlap_with_metal() {
        overlap(Device::Metal);
    }

    /// Hold every worker after its answer until all of them have one. A server
    /// that ran requests in turn would never fill the room and would fail here.
    fn overlap(device: Device) {
        // An eighth of the library keeps the unoptimized test build quick.
        let app = App {
            open: |program, device, after| search(program, "shelf", device, after),
            ..TUNES
        };
        const WORKERS: usize = 3;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (arrive, arrivals) = mpsc::channel();
        let mut gates = vec![];
        let hooks = (0..WORKERS)
            .map(|_| {
                let (open, gate) = mpsc::channel::<()>();
                gates.push(open);
                let arrive = arrive.clone();
                Box::new(move || {
                    arrive.send(()).unwrap();
                    gate.recv_timeout(JOB_TIME).expect("open the gate");
                }) as Hook
            })
            .collect();
        let server = std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(move || {
                let p = app.link().unwrap();
                let pool = Pool::start(app, device, reactor::ACTIVE, hooks).unwrap();
                reactor::run(&p, listener, WORKERS + 1, Some(&pool)).unwrap();
            })
            .unwrap();
        let send = |path: &str| {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(JOB_TIME + WRITE_TIME))
                .unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            stream
        };
        let body = |mut stream: TcpStream| {
            let mut wire = String::new();
            stream.read_to_string(&mut wire).unwrap();
            wire.split_once("\r\n\r\n").unwrap().1.to_owned()
        };
        let asked = [
            ("E-E-F-G-G-F-E-D-C-C-D", "Ode to Joy"),
            ("C-C-G-G-A-Bb-G-F-F-E", "Twinkle, Twinkle, Little Star"),
            ("Eb-E-Eb-E-B-D-C-A-C-E", "Für Elise"),
        ];
        let replies = asked.map(|(notes, _)| send(&format!("/tune/{notes}")));
        for _ in 0..WORKERS {
            arrivals
                .recv_timeout(JOB_TIME)
                .expect("every request holds a worker");
        }
        // All three jobs are in flight and the reactor still answers.
        assert_eq!(body(send("/health")), "ok\n");
        for gate in &gates {
            gate.send(()).unwrap();
        }
        let mut workers = std::collections::BTreeSet::new();
        for (stream, (_, tune)) in replies.into_iter().zip(asked) {
            let reply: Json = serde_json::from_str(&body(stream)).unwrap();
            assert_eq!(reply["tune"], tune);
            let used = if matches!(device, Device::Metal) {
                "metal"
            } else {
                "cpu"
            };
            assert_eq!(reply["device"], used);
            workers.insert(reply["worker"].as_u64().unwrap());
        }
        assert_eq!(workers.len(), WORKERS);
        server.join().unwrap();
    }
}
