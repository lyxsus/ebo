//! Workers that run functions of an Ebo program. Only portable input and results
//! cross the thread boundary. Each worker owns its VM and Metal state.
use super::{Result, contract, err, open};
use ebo_modules::Program;
use ebo_runtime::program::{Value, encode, vm::Prepared};
use serde_json::{Value as Json, json};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Instant,
};

pub type Receipt = Result<Json>;
/// Turns one validated input into a portable receipt on the worker's thread.
type Task<'a> = Box<dyn FnMut(String) -> Receipt + 'a>;
/// How a worker prepares the program of its task.
pub type Work = for<'a> fn(&'a Program, Device, Hook) -> Result<Task<'a>>;
pub const KEYED: Work = keyed;
pub const DENSE: Work = dense;

#[derive(Clone, Copy)]
pub enum Device {
    Cpu,
    Metal,
}
/// Runs on the worker after each completed device step.
pub type Hook = Box<dyn FnMut() + Send>;

struct Job {
    input: String,
    reply: mpsc::Sender<Receipt>,
    // The single producer is the socket reactor. A held ticket counts
    // toward admission even if the requesting peer has timed out.
    ticket: Arc<()>,
}
pub struct Pool {
    tx: mpsc::SyncSender<Job>,
    ticket: Arc<()>,
    limit: usize,
}

impl Pool {
    /// Start one worker per hook. At most `limit` jobs may run or wait.
    pub fn start(
        task: String,
        work: Work,
        device: Device,
        limit: usize,
        hooks: Vec<Hook>,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Job>(limit);
        let queue = Arc::new(Mutex::new(rx));
        let epoch = Instant::now();
        for (worker, hook) in hooks.into_iter().enumerate() {
            let (queue, task) = (queue.clone(), task.clone());
            std::thread::Builder::new()
                .name(format!("ebo-http-{worker}"))
                .stack_size(32 << 20)
                .spawn(move || {
                    let program = match open(&task, &[]) {
                        Ok(p) => p,
                        Err(e) => {
                            eprintln!("worker link failed: {e}");
                            return;
                        }
                    };
                    match work(&program, device, hook) {
                        Ok(task) => serve(task, &queue, worker, epoch),
                        Err(e) => eprintln!("worker start failed: {e}"),
                    }
                })
                .map_err(err)?;
        }
        Ok(Self {
            tx,
            ticket: Arc::new(()),
            limit,
        })
    }
    /// Hand out a job, or fail with `busy` or `failed`.
    pub fn submit(
        &self,
        input: String,
    ) -> std::result::Result<mpsc::Receiver<Receipt>, &'static str> {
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
fn keyed(program: &Program, device: Device, mut after_tile: Hook) -> Result<Task<'_>> {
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
fn dense(program: &Program, device: Device, after: Hook) -> Result<Task<'_>> {
    search(program, "library", device, after)
}
fn search<'a>(
    program: &'a Program,
    library: &str,
    device: Device,
    mut after: Hook,
) -> Result<Task<'a>> {
    let mut vm = Prepared::new(program);
    vm.enable_jit();
    let name = match device {
        Device::Cpu => "cpu",
        Device::Metal => {
            vm.enable_dense_metal()?;
            "metal"
        }
    };
    let (library, _) = vm.call(library, vec![]).map_err(err)?;
    Ok(Box::new(move |input| {
        let args = vec![library.clone(), Value::String(input.into())];
        let (value, _) = vm.call("answer", args).map_err(err)?;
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

#[cfg(test)]
mod tests {
    use super::{super::*, *};
    use std::{
        io::Read,
        net::{SocketAddr, TcpStream},
        thread::JoinHandle,
    };

    /// As in http.ebo.
    const JOB_TIME: Duration = Duration::from_secs(15);

    /// Serve connections as the binary does, on a thread that is large enough.
    fn serve<H: Host>(
        connections: i64,
        host: impl FnOnce(Server) -> H + Send + 'static,
    ) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let run = move || {
            let mut host = host(Server {
                sockets: Some(Sockets::new(listener).unwrap()),
                ..Server::default()
            });
            let arguments = [16, connections].map(Value::Integer).to_vec();
            let tool = Tool::named("http");
            tool.run("connections", arguments, &mut host).unwrap();
        };
        let thread = std::thread::Builder::new().stack_size(32 << 20);
        (address, thread.spawn(run).unwrap())
    }

    fn request(address: SocketAddr, path: &str) -> TcpStream {
        let wait = Some(JOB_TIME + Duration::from_secs(1));
        let mut stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(wait).unwrap();
        stream.set_write_timeout(wait).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        stream
    }

    fn response(mut stream: TcpStream, code: u16) -> String {
        let mut wire = String::new();
        stream.read_to_string(&mut wire).unwrap();
        let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with(&format!("HTTP/1.1 {code} ")), "{wire}");
        let length = format!("Content-Length: {}", body.len());
        assert!(headers.lines().any(|h| h == length));
        body.to_owned()
    }

    /// Gives the first job almost no time.
    struct Hurry(Server, bool);
    impl Host for Hurry {
        fn perform(&mut self, primitive: &str, mut value: Value) -> Result<Value> {
            if primitive == "submit"
                && !std::mem::replace(&mut self.1, true)
                && let Value::Record(fields) = &mut value
            {
                fields.insert("milliseconds".into(), Value::Integer(50));
            }
            self.0.perform(primitive, value)
        }
    }

    #[test]
    fn job_failures_resume_only_the_requesting_connection() {
        let depot = || Some(open("depot-server.ebo", &["server.ebo", "depot.ebo"]).unwrap());
        let failed = r#"{"error":"compute failed"}"#;
        let (address, server) = serve(1, move |server| Server {
            program: depot(),
            ..server
        });
        assert_eq!(response(request(address, "/depot/a"), 503), failed);
        server.join().unwrap();

        let (tx, jobs) = mpsc::sync_channel(1);
        let pool = Pool {
            tx,
            ticket: Arc::new(()),
            limit: 1,
        };
        let (address, server) = serve(5, move |server| {
            let (program, pool) = (depot(), Some(pool));
            Hurry(
                Server {
                    program,
                    pool,
                    ..server
                },
                false,
            )
        });
        let late = r#"{"error":"compute timeout"}"#;
        assert_eq!(response(request(address, "/depot/a"), 504), late);
        let job = jobs.recv().unwrap();
        let busy = r#"{"error":"worker busy"}"#;
        assert_eq!(response(request(address, "/depot/a"), 503), busy);
        assert!(job.reply.send(Err("late".into())).is_err());
        drop(job);
        let wrong = json!({
            "value":{"depot":"a","items":2,"kinds":2}, "device":"metal", "tiles":2,"contractions":2
        });
        let mismatch = r#"{"error":"reference mismatch"}"#;
        for (answer, code, body) in [
            (None, 503, failed),
            (Some(Err("device failed".into())), 503, failed),
            (Some(Ok(wrong)), 500, mismatch),
        ] {
            let stream = request(address, "/depot/a");
            let job: Job = jobs.recv().unwrap();
            if let Some(answer) = answer {
                job.reply.send(answer).unwrap();
            }
            drop(job);
            assert_eq!(response(stream, code), body);
        }
        server.join().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires real Metal hardware and loopback TCP"]
    fn pending_metal_job_allows_health_and_limits_admission() {
        let (started, first_tile) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (addr, server) = serve(5, move |server| {
            let mut first = true;
            let hook: Hook = Box::new(move || {
                if first {
                    first = false;
                    started.send(()).unwrap();
                    gate.recv_timeout(Duration::from_secs(4))
                        .expect("release second product");
                }
            });
            let pool = Pool::start("depot.ebo".into(), KEYED, Device::Metal, 1, vec![hook]);
            Server {
                program: Some(open("depot-server.ebo", &["server.ebo", "depot.ebo"]).unwrap()),
                pool: Some(pool.unwrap()),
                ..server
            }
        });
        let request = |path: &str| request(addr, path);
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
            std::io::ErrorKind::WouldBlock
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
        const WORKERS: usize = 3;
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
        let (addr, server) = serve(WORKERS as i64 + 1, move |server| {
            // An eighth of the library keeps the unoptimized test build quick.
            let shelf: Work = |program, device, after| search(program, "shelf", device, after);
            let pool = Pool::start("tunes.ebo".into(), shelf, device, 16, hooks).unwrap();
            Server {
                program: Some(open("tunes-server.ebo", &["server.ebo", "tunes.ebo"]).unwrap()),
                pool: Some(pool),
                ..server
            }
        });
        let asked = [
            ("E-E-F-G-G-F-E-D-C-C-D", "Ode to Joy"),
            ("C-C-G-G-A-Bb-G-F-F-E", "Twinkle, Twinkle, Little Star"),
            ("Eb-E-Eb-E-B-D-C-A-C-E", "Für Elise"),
        ];
        let replies = asked.map(|(notes, _)| request(addr, &format!("/tune/{notes}")));
        for _ in 0..WORKERS {
            arrivals
                .recv_timeout(JOB_TIME)
                .expect("every request holds a worker");
        }
        // All three jobs are in flight and the reactor still answers.
        assert_eq!(response(request(addr, "/health"), 200), "ok\n");
        for gate in &gates {
            gate.send(()).unwrap();
        }
        let mut workers = std::collections::BTreeSet::new();
        for (stream, (_, tune)) in replies.into_iter().zip(asked) {
            let reply: Json = serde_json::from_str(&response(stream, 200)).unwrap();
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
