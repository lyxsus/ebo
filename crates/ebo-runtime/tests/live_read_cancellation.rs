//! Request-local cancellation must never withdraw an unrelated owner's output.
//! The request cell and permits are test host state. Only the runtime owns the signal.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    memory::{Allowance, CancelRead, Cancelled, checkpoint, read_scope, within},
    program::{Engine, Value, live::Process},
    reactive::{Error, Feed, Receipt},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::{
    future::Future,
    panic::catch_unwind,
    pin::pin,
    sync::{Arc, Mutex, OnceLock, TryLockError, mpsc},
    task::{Context, Waker},
    thread,
    time::Duration,
};

const KEYED: &str = include_str!("../../../integration/live/keyed.ebo");
const INPUT: &str = include_str!("../../../integration/live/keyed-input.jsonl");
const EXPECTED: &str = include_str!("../../../integration/live/keyed-output.jsonl");
const TIMEOUT: Duration = Duration::from_secs(10);

fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("unexpected resource")
}

fn link(text: &str) -> Program {
    Program::link(Source::new("test.ebo", text), deny).unwrap()
}

// One cell per host request. None records a disconnect before publication.
#[derive(Default)]
struct Request(OnceLock<Option<CancelRead>>);

impl Request {
    fn register(&self, signal: CancelRead) -> Result<(), &'static str> {
        if let Err(Some(late)) = self.0.set(Some(signal)) {
            if self.0.get().unwrap().is_some() {
                return Err("duplicate registration");
            }
            late.cancel();
        }
        Ok(())
    }

    fn disconnect(&self) -> bool {
        self.0
            .get_or_init(|| None)
            .as_ref()
            .is_some_and(CancelRead::cancel)
    }
}

fn graph() -> (Feed, ebo_runtime::algebra::Plan) {
    let program = link(include_str!("../../../integration/live/count.ebo"));
    let mut reader = deny;
    let mut engine = Engine::new(&program, &mut reader);
    let Value::Snapshot(view) = engine.select("source").unwrap() else {
        panic!()
    };
    let Value::Pattern(plan) = engine.select("items").unwrap() else {
        panic!()
    };
    (Feed::new(view).unwrap(), *plan)
}

#[test]
fn disconnect_before_admission_or_registration_never_enters_the_read() {
    let (mut feed, plan) = graph();
    let mut sub = feed.subscribe(plan, &[], 4096, ()).unwrap();
    let queued = Request::default();
    {
        let mut waiting = pin!(async {
            feed.ready().await;
            let (scope, signal) = read_scope();
            queued.register(signal).unwrap();
            scope.run(|| panic!("abandoned read executed"))
        });
        assert!(
            waiting
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        // Drop the pending future while the initial batch still holds credit.
    }
    let first = sub.try_next().unwrap().unwrap();
    sub.settle(&first, ()).unwrap();
    assert!(queued.0.get().is_none());

    let admitted = Request::default();
    assert!(!admitted.disconnect());
    let (scope, signal) = read_scope();
    admitted.register(signal.clone()).unwrap();
    assert!(!signal.cancel());
    assert_eq!(
        scope.run(|| panic!("cancelled read entered")),
        Err::<(), _>(Cancelled::Before)
    );
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Point {
    Reading,
    SecondLoad,
    Observed(Cancelled),
    ScopeExited(Result<(), Cancelled>),
}

fn read(site: Cancelled, pause: &impl Fn(Point)) -> bool {
    if site == Cancelled::Host {
        // Stop between two serialized rows. The buffer stays on this worker.
        let first: Json = serde_json::from_str(EXPECTED.lines().next().unwrap()).unwrap();
        let rows = first["output"]["added"].as_array().unwrap();
        let mut body = Vec::new();
        for row in rows {
            if !body.is_empty() {
                pause(Point::Reading);
            }
            if checkpoint().is_err() {
                return false;
            }
            serde_json::to_writer(&mut body, row).unwrap();
            body.push(b'\n');
        }
        return true;
    }
    let p = link(r#"result = add(snapshot(load("base.ttl")), load("delta.ttl"))."#);
    let mut reader = |_: &str, path: &str| {
        pause(match path {
            "base.ttl" => Point::Reading,
            "delta.ttl" => Point::SecondLoad,
            _ => panic!("unexpected load"),
        });
        Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
    };
    Engine::new(&p, &mut reader)
        .run_checked(Some("result"))
        .is_ok()
}

// A rendezvous before the next checkpoint and another after scope teardown.
// The handler holds its permit until the worker has actually returned.
struct Probe {
    request: Request,
    permit: Arc<Mutex<()>>,
    events: mpsc::Receiver<Point>,
    resume: mpsc::Sender<()>,
    handler: thread::JoinHandle<Result<(), Cancelled>>,
}

impl Probe {
    fn start(site: Cancelled, allowance: Allowance) -> Self {
        let request = Request::default();
        let (scope, signal) = read_scope();
        request.register(signal).unwrap();
        println!(
            "registered {site:?}, limits={}",
            allowance != Allowance::default()
        );
        let permit = Arc::new(Mutex::new(()));
        let held = permit.clone();
        let (tx, events) = mpsc::channel();
        let (resume, proceed) = mpsc::channel();
        let handler = thread::spawn(move || {
            let _permit = held.lock().unwrap();
            thread::spawn(move || {
                let pause = |point| {
                    tx.send(point).unwrap();
                    proceed.recv_timeout(TIMEOUT).unwrap();
                };
                let result = scope.run(|| {
                    let (completed, limit) = within(allowance, || read(site, &pause));
                    assert_eq!(limit, None);
                    let observed = checkpoint();
                    assert_eq!(observed, if completed { Ok(()) } else { Err(site) });
                    if let Err(reason) = observed {
                        pause(Point::Observed(reason));
                    }
                });
                assert_eq!(checkpoint(), Ok(()));
                pause(Point::ScopeExited(result));
                result
            })
            .join()
            .unwrap()
        });
        Self {
            request,
            permit,
            events,
            resume,
            handler,
        }
    }

    fn expect(&self, point: Point) {
        let observed = self.events.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(observed, point);
        self.occupied();
        println!("{observed:?}, permit held");
    }

    fn cancel(&self) {
        let won = self.request.disconnect();
        assert!(won);
        assert!(!self.request.disconnect());
        self.occupied();
        println!("signal won={won}, permit held");
    }

    fn occupied(&self) {
        assert!(matches!(
            self.permit.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
    }

    fn advance(&self) {
        self.resume.send(()).unwrap();
    }

    fn finish(self, expected: Result<(), Cancelled>) {
        if let Err(site) = expected {
            self.expect(Point::Observed(site));
            self.advance();
        }
        self.expect(Point::ScopeExited(expected));
        assert!(!self.request.disconnect());
        self.advance();
        let result = self.handler.join().unwrap();
        assert_eq!(result, expected);
        assert!(self.permit.try_lock().is_ok());
        println!(
            "worker joined, permit available, accepted={}",
            result.is_ok()
        );
    }
}

#[test]
fn registration_first_rejects_replacement_and_stops_at_the_typed_checkpoint() {
    let request = Request::default();
    let (scope, signal) = read_scope();
    request.register(signal).unwrap();
    let (other, foreign) = read_scope();
    assert_eq!(request.register(foreign), Err("duplicate registration"));
    assert!(request.disconnect());
    assert!(!request.disconnect());
    assert_eq!(
        scope.run(|| panic!("late callback")),
        Err::<(), _>(Cancelled::Before)
    );
    assert_eq!(other.run(checkpoint), Ok(Ok(())));

    let limits = Allowance {
        time: Some(Duration::from_secs(60)),
        bytes: Some(128 << 20),
    };
    for allowance in [Allowance::default(), limits] {
        for site in [Cancelled::Evaluator, Cancelled::Host] {
            let read = Probe::start(site, allowance);
            read.expect(Point::Reading);
            read.cancel();
            read.advance();
            read.finish(Err(site));
        }
    }
}

#[test]
fn retired_signals_cannot_target_the_next_request_on_the_same_worker() {
    let (ok, done) = read_scope();
    assert_eq!(ok.run(|| 23), Ok(23));
    let (error, failed) = read_scope();
    assert_eq!(
        error.run(|| Err::<(), _>("application error")),
        Ok(Err("application error"))
    );
    let (panic_scope, unwound) = read_scope();
    assert!(catch_unwind(|| panic_scope.run(|| panic!("test unwind"))).is_err());
    let (last, stopped) = read_scope();
    assert_eq!(
        last.run(|| {
            assert!(stopped.cancel());
            42
        }),
        Err(Cancelled::Completion)
    );

    let (fresh, current) = read_scope();
    let outcome = fresh.run(|| {
        thread::spawn(move || {
            for stale in [done, failed, unwound, stopped] {
                assert!(!stale.cancel());
            }
        })
        .join()
        .unwrap();
        assert_eq!(checkpoint(), Ok(()));
        47
    });
    assert_eq!(outcome, Ok(47));
    assert!(!current.cancel());
}

#[test]
fn pending_m45_delivery_survives_an_unrelated_worker_stop() {
    let p = link(KEYED);
    let (mut a, mut b) = (deny, deny);
    let mut peer = Process::open_acknowledged(&p, "owners", &mut a).unwrap();
    let foreign = Process::open_acknowledged(&p, "owners", &mut b).unwrap();
    let (initial, snapshot) = peer.pending_delivery().unwrap();
    let snapshot = snapshot.clone();
    let parse = |line: &str| serde_json::from_str::<Json>(line).unwrap();
    let mut expected = EXPECTED.lines().map(parse);
    assert_eq!(snapshot, expected.next().unwrap()["output"]);
    let unchanged = |peer: &mut Process<'_>| {
        assert_eq!(peer.revision(), 0);
        assert_eq!(peer.pending_delivery(), Some((initial.clone(), &snapshot)));
        assert!(
            peer.apply(0, "", "")
                .unwrap_err()
                .contains("unacknowledged")
        );
    };
    unchanged(&mut peer);
    let read = Probe::start(Cancelled::Evaluator, Allowance::default());
    let connected = Probe::start(Cancelled::Evaluator, Allowance::default());
    read.expect(Point::Reading);
    connected.expect(Point::Reading);
    read.cancel();
    unchanged(&mut peer);
    read.advance();
    connected.advance();
    connected.expect(Point::SecondLoad);
    read.finish(Err(Cancelled::Evaluator));
    connected.occupied();
    assert!(matches!(
        peer.acknowledge(&foreign.pending_delivery().unwrap().0),
        Err(Error::StaleAttempt)
    ));
    unchanged(&mut peer);
    assert_eq!(peer.acknowledge(&initial).unwrap(), Receipt::Accepted(0));
    for edit in INPUT.lines().map(parse) {
        let reply = expected.next().unwrap();
        let revision = reply["revision"].as_u64().unwrap();
        if edit["inspect"] == true {
            assert_eq!(reply["status"], "running");
            assert_eq!(json!(peer.stages().collect::<Vec<_>>()), reply["stages"]);
        } else if edit["cancel"] == true {
            assert_eq!(reply["status"], "cancelled");
            peer.cancel();
        } else {
            let result = peer.apply(
                edit["base"].as_u64().unwrap(),
                edit["add"].as_str().unwrap_or(""),
                edit["remove"].as_str().unwrap_or(""),
            );
            match reply["status"].as_str().unwrap() {
                "accepted" => {
                    assert_eq!(result.unwrap().as_ref(), reply.get("output"));
                    let (id, value) = peer.pending_delivery().unwrap();
                    assert_eq!(value, &reply["output"]);
                    assert_eq!(peer.acknowledge(&id).unwrap(), Receipt::Accepted(revision));
                }
                "idle" => assert_eq!(result.unwrap(), None),
                "error" => {
                    assert_eq!(reply["resnapshot"], true);
                    assert!(result.unwrap_err().contains("stale feed revision"));
                }
                _ => panic!("unexpected reply"),
            }
        }
        assert_eq!(peer.revision(), revision);
        assert!(peer.pending_delivery().is_none());
        println!("M45 {} at {}", reply["status"], peer.revision());
    }
    assert!(expected.next().is_none());
    connected.advance();
    connected.finish(Ok(()));
}

#[test]
fn lost_write_acknowledgement_requires_reconciliation_outside_any_read_scope() {
    // A disconnected caller has identical evidence before and after commit.
    // A fresh subscription on the surviving feed is the independent observer.
    for committed in [false, true] {
        let (mut feed, plan) = graph();
        let request = Request::default();
        let (tx, rx) = mpsc::channel();
        let write = Data::load("write.ttl", b"<urn:a> <urn:tasks:tag> 1 .").unwrap();
        let next = feed.current().revise(write.into()).unwrap();
        drop(rx);
        assert!(!request.disconnect());
        if committed {
            let revision = feed.try_commit(0, next.into()).unwrap();
            assert!(tx.send(revision).is_err());
        } else {
            drop(tx);
        }
        assert!(matches!(request.0.get(), Some(None)));
        let mut observer = feed.subscribe(plan, &[], 4096, ()).unwrap();
        let snapshot = observer.try_next().unwrap().unwrap();
        assert_eq!(snapshot.batch().revision, u64::from(committed));
        assert_eq!(snapshot.batch().added.len(), usize::from(committed));
        println!(
            "lost reply, reconciled rows={}",
            snapshot.batch().added.len()
        );
        if committed {
            assert_eq!(snapshot.batch().added[0][0].text(), "urn:a");
        }
    }
}
