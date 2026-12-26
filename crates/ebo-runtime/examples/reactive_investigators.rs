//! Four live Ebo investigators on a finite, deterministic host schedule.
//! Supply the sibling investigation/engine.ebo path under native ownership.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{
        Engine, Reader, Value,
        live::{Edit, Process, Progress},
    },
    reactive::{Attempt, Error, Feed, Receipt, Subscription},
    view::Data,
};
use serde_json::{Value as Json, json};
use std::{
    future::Future,
    pin::pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    task::{Context, Wake, Waker},
    time::Instant,
};

const SOURCE: &str = include_str!("../../../integration/live/investigator.ebo");
const RESULTS: &str = "\nresultQuery = pattern(?packet, ?status) { ?packet result ?status. }.\n";
const STAGES: [&str; 3] = ["decodeMessage", "classifyMessage", "handle"];
const BUDGET: usize = 4096;

fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("unexpected external read")
}

#[derive(Default)]
struct Signal(AtomicUsize);
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, SeqCst);
    }
}

struct Consumer {
    sub: Subscription<Option<Json>>,
    pending: Option<(Attempt, Json)>,
}

impl Consumer {
    fn accept(&mut self) {
        let (attempt, output) = self.pending.take().unwrap();
        let revision = attempt.batch().revision;
        let record = Some(output);
        assert_eq!(
            self.sub.settle(&attempt, record.clone()).unwrap(),
            Receipt::Accepted(revision)
        );
        assert_eq!(
            self.sub.settle(&attempt, record).unwrap(),
            Receipt::Duplicate(revision)
        );
        assert!(matches!(
            self.sub.settle(&attempt, None),
            Err(Error::Conflict)
        ));
        assert_eq!(self.sub.cursor(), Some(revision));
        let accepted = self.sub.state().as_ref().unwrap();
        println!(
            "{}",
            json!({"kind":"ack","owner":accepted["scope"],"revision":revision})
        );
    }

    fn retry(&mut self) {
        let (old, output) = self.pending.take().unwrap();
        let replacement = self.sub.retry().unwrap();
        assert!(std::ptr::eq(old.batch(), replacement.batch()));
        assert!(matches!(
            self.sub.settle(&old, Some(output.clone())),
            Err(Error::StaleAttempt)
        ));
        assert_eq!(self.sub.cursor(), Some(0));
        assert!(self.sub.state().is_none());
        self.pending = Some((replacement, output));
        self.accept();
    }
}

// Publish a keyed notice. The producer retains the complete decision
// until the downstream consumer acknowledges this particular revision.
struct Results {
    feed: Feed,
    consumer: Consumer,
}

impl Results {
    fn publish(&mut self, owner: &str, revision: u64, output: Json) {
        let packet = format!("urn:decision:{owner}:{revision}");
        let status = format!(
            "urn:status:{}",
            output["decision"]["status"].as_str().unwrap()
        );
        let graph = format!("<{packet}> <urn:investigation:result> <{status}> .");
        let data = Data::load("result.ttl", graph.as_bytes()).unwrap();
        let next = Rc::new(self.feed.current().revise(data.into()).unwrap());
        let signal = Arc::new(Signal::default());
        let waker = Waker::from(signal.clone());
        let mut cx = Context::from_waker(&waker);
        let sub = &mut self.consumer.sub;
        {
            let mut wait = pin!(sub.next());
            assert!(wait.as_mut().poll(&mut cx).is_pending());
            assert_eq!(self.feed.try_commit(revision - 1, next).unwrap(), revision);
            assert_eq!(signal.0.load(SeqCst), 1);
            let std::task::Poll::Ready(Ok(Some(attempt))) = wait.as_mut().poll(&mut cx) else {
                panic!("missed native publication")
            };
            let batch = attempt.batch();
            assert_eq!(
                (batch.previous, batch.revision),
                (Some(revision - 1), revision)
            );
            assert_eq!(batch.added.len(), 1);
            assert_eq!(batch.removed.len(), usize::from(revision > 1));
            assert_eq!(batch.added[0][0].text(), packet);
            assert_eq!(batch.added[0][1].text(), status);
            assert!(batch.bytes <= BUDGET);
            assert!(self.consumer.pending.replace((attempt, output)).is_none());
        }
        assert!(matches!(sub.try_next(), Err(Error::InFlight)));
        assert!(matches!(
            self.feed.try_commit(revision, self.feed.current().clone()),
            Err(Error::Full)
        ));
        assert_eq!(self.feed.revision(), revision);
    }
}

struct Message {
    id: String,
    action: String,
    value: &'static str,
    turtle: String,
}

struct Owner<'a> {
    name: &'static str,
    process: Process<'a>,
    results: Results,
    // These oracle inputs and outputs never drive live decisions.
    history: Vec<(String, Json)>,
    previous: String,
}

impl<'a> Owner<'a> {
    fn open(name: &'static str, program: &'a Program, reader: &'a mut Reader<'a>) -> Self {
        let process = Process::open_acknowledged(program, "investigator", reader).unwrap();
        assert!(process.pending_delivery().is_none());
        assert_eq!(process.stages().collect::<Vec<_>>(), STAGES);
        let mut offline = deny;
        let mut engine = Engine::new(program, &mut offline);
        let Value::Snapshot(empty) = engine.select("research").unwrap() else {
            panic!()
        };
        let Value::Pattern(plan) = engine.select("resultQuery").unwrap() else {
            panic!()
        };
        let mut feed = Feed::new(empty).unwrap();
        let mut sub = feed.subscribe(*plan, &[], BUDGET, None).unwrap();
        let initial = sub.try_next().unwrap().unwrap();
        assert!(initial.batch().added.is_empty());
        assert_eq!(sub.settle(&initial, None).unwrap(), Receipt::Accepted(0));
        let consumer = Consumer { sub, pending: None };
        Self {
            name,
            process,
            results: Results { feed, consumer },
            history: vec![],
            previous: String::new(),
        }
    }

    // Return process credit only once the separate result consumer has
    // accepted this exact revision and record.
    fn acknowledge_output(&mut self) {
        let (id, output) = self.process.pending_delivery().unwrap();
        let sub = &self.results.consumer.sub;
        assert_eq!(sub.cursor(), Some(id.revision()));
        assert_eq!(sub.state().as_ref(), Some(output));
        assert_eq!(
            self.process.acknowledge(&id).unwrap(),
            Receipt::Accepted(id.revision())
        );
        assert_eq!(
            self.process.acknowledge(&id).unwrap(),
            Receipt::Duplicate(id.revision())
        );
        assert!(self.process.pending_delivery().is_none());
    }

    fn message(&self) -> Message {
        let revision = self.process.revision();
        assert_eq!(self.results.consumer.sub.cursor(), Some(revision));
        let requested = self
            .results
            .consumer
            .sub
            .state()
            .as_ref()
            .map_or("", |o| o["decision"]["actionId"].as_str().unwrap());
        let (action, value) = match (requested, self.name) {
            ("", _) => ("prediction-failure", "lookup-missed"),
            ("cache", "a" | "c") => ("cache", "miss"),
            ("cache", "b") => ("cache", "hit"),
            ("cache", "d") => ("cache", "unknown"),
            ("source", "a") => ("source", "present"),
            ("source", "c") => ("source", "absent"),
            _ => panic!("unexpected probe"),
        };
        // The same receipt IRIs deliberately occur in different processes.
        let id = format!("urn:msg:{}", revision + 1);
        let owner = self.name;
        let turtle = format!(
            r#"<{id}> <urn:investigation:scope> "{owner}" ; <urn:investigation:action> "{action}" ; <urn:investigation:value> "{value}" ."#
        );
        Message {
            id,
            action: action.to_owned(),
            value,
            turtle,
        }
    }

    fn replay(&self, program: &Program) {
        let mut offline = deny;
        let (mut serial, _) = Process::open(program, "investigator", &mut offline).unwrap();
        let mut previous = "";
        for (i, (message, expected)) in self.history.iter().enumerate() {
            let got = serial.apply(i as u64, message, previous).unwrap().unwrap();
            assert_eq!(got, *expected);
            previous = message;
        }
        assert_eq!(serial.revision(), self.process.revision());
        println!(
            "{}",
            json!({"kind":"serial","owner":self.name,"revisions":serial.revision()})
        );
    }
}

// All owners in a sweep have an unpublished edit at the same time.
struct Turn<'a, 'p> {
    name: &'static str,
    revision: u64,
    message: Message,
    edit: Option<Edit<'a, 'p>>,
    results: &'a mut Results,
    history: &'a mut Vec<(String, Json)>,
    previous: &'a mut String,
}

fn round(number: usize, owners: &mut [&mut Owner<'_>]) {
    let mut turns = Vec::new();
    for owner in owners.iter_mut() {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(
            pin!(owner.results.feed.ready())
                .as_mut()
                .poll(&mut cx)
                .is_ready()
        );
        let message = owner.message();
        let base = owner.process.revision();
        let edit = owner
            .process
            .begin(base, &message.turtle, &owner.previous)
            .unwrap();
        turns.push(Turn {
            name: owner.name,
            revision: base + 1,
            message,
            edit: Some(edit),
            results: &mut owner.results,
            history: &mut owner.history,
            previous: &mut owner.previous,
        });
    }
    for (index, stage) in STAGES.iter().enumerate() {
        for t in &mut turns {
            let edit = t.edit.take().unwrap();
            assert_eq!(edit.next_stage(), Some((index, *stage)));
            let start = Instant::now();
            let progress = edit.step().unwrap();
            let ns = start.elapsed().as_nanos();
            println!(
                "{}",
                json!({"kind":"step","round":number,"owner":t.name,"stage":stage,"elapsed_ns":ns})
            );
            match progress {
                Progress::Pending(next) => {
                    assert!(index < 2);
                    t.edit = Some(next);
                }
                Progress::Complete(output) => {
                    assert_eq!(index, 2);
                    let output = output.unwrap();
                    assert_eq!(output["scope"], t.name);
                    t.results.publish(t.name, t.revision, output.clone());
                    let batch = t.results.consumer.pending.as_ref().unwrap().0.batch();
                    println!(
                        "{}",
                        json!({
                            "kind":"commit", "round":number, "owner":t.name, "revision":t.revision,
                            "id":t.message.id, "action":t.message.action, "value":t.message.value,
                            "output":output, "packet":batch.added[0][0].text(),
                            "status_iri":batch.added[0][1].text(), "bytes":batch.bytes,
                            "previous":batch.previous, "published":batch.revision,
                        })
                    );
                    *t.previous = t.message.turtle.clone();
                    t.history.push((t.message.turtle.clone(), output));
                    if number != 0 && !(number == 8 && t.name == "d") {
                        t.results.consumer.accept();
                    }
                }
            }
        }
    }
    assert!(turns.iter().all(|t| t.edit.is_none()));
    drop(turns);
    for owner in owners {
        let revision = owner.process.revision();
        let (id, _) = owner.process.pending_delivery().unwrap();
        assert_eq!(id.revision(), revision);
        // The host cannot accidentally advance even with an idle edit.
        assert!(
            owner
                .process
                .apply(revision, "", "")
                .unwrap_err()
                .contains("unacknowledged")
        );
        assert_eq!(owner.process.pending_delivery().unwrap().0, id);
        if owner.results.consumer.pending.is_none() {
            owner.acknowledge_output();
        }
    }
}

fn main() {
    let engine =
        std::fs::read_to_string(std::env::args().nth(1).expect("path to engine.ebo")).unwrap();
    let program = Program::link(
        Source::new("investigator.ebo", format!("{SOURCE}{RESULTS}")),
        |_, path| {
            assert_eq!(path, "src::engine");
            Ok(Source::new("engine.ebo", engine.clone()))
        },
    )
    .unwrap();
    let (mut ra, mut rb, mut rc, mut rd) = (deny, deny, deny, deny);
    let mut a = Owner::open("a", &program, &mut ra);
    let mut b = Owner::open("b", &program, &mut rb);
    let mut c = Owner::open("c", &program, &mut rc);
    let mut d = Owner::open("d", &program, &mut rd);
    round(0, &mut [&mut a, &mut b, &mut c, &mut d]);

    // An attempt cannot settle a different owner's identical revision.
    {
        let mut all = [&mut a, &mut b, &mut c, &mut d];
        for i in 0..4 {
            let (before, after) = all.split_at_mut(i);
            let (target, rest) = after.split_first_mut().unwrap();
            let sub = &mut target.results.consumer.sub;
            for foreign in before.iter().chain(rest.iter()) {
                let foreign_id = foreign.process.pending_delivery().unwrap().0;
                assert!(matches!(
                    target.process.acknowledge(&foreign_id),
                    Err(Error::StaleAttempt)
                ));
                let (attempt, record) = foreign.results.consumer.pending.as_ref().unwrap();
                assert!(matches!(
                    sub.settle(attempt, Some(record.clone())),
                    Err(Error::StaleAttempt)
                ));
                assert_eq!(sub.cursor(), Some(0));
                assert!(sub.state().is_none());
            }
        }
    }
    a.results.consumer.accept();
    b.results.consumer.accept();
    a.acknowledge_output();
    b.acknowledge_output();
    let (ma, mb) = (a.message(), b.message());
    for (owner, wrong, correct, steps) in [(&mut a, &mb, &ma, 1), (&mut b, &ma, &mb, 2)] {
        let err = owner
            .process
            .apply(1, &wrong.turtle, &owner.previous)
            .unwrap_err();
        assert!(
            err.contains("receipt does not match the pending probe"),
            "{err}"
        );
        let mut edit = owner
            .process
            .begin(1, &correct.turtle, &owner.previous)
            .unwrap();
        for _ in 0..steps {
            let Progress::Pending(next) = edit.step().unwrap() else {
                panic!()
            };
            edit = next;
        }
        drop(edit);
        assert_eq!(owner.process.revision(), 1);
    }
    println!(
        "{}",
        json!({"kind":"isolation","foreign_attempts":12,"swapped_replies":2,"aborted_edits":2})
    );

    let delayed = Arc::new(Signal::default());
    let failed = Arc::new(Signal::default());
    let slow_waker = Waker::from(delayed.clone());
    let fail_waker = Waker::from(failed.clone());
    let mut slow_cx = Context::from_waker(&slow_waker);
    let mut fail_cx = Context::from_waker(&fail_waker);
    {
        let mut retry_credit = pin!(d.results.feed.ready());
        assert!(retry_credit.as_mut().poll(&mut fail_cx).is_pending());
        {
            let mut credit = pin!(c.results.feed.ready());
            assert!(credit.as_mut().poll(&mut slow_cx).is_pending());
            for r in 1..4 {
                round(r, &mut [&mut a, &mut b]);
            }
            assert_eq!(delayed.0.load(SeqCst), 0);
            c.results.consumer.accept();
            assert_eq!(delayed.0.load(SeqCst), 1);
            assert!(credit.as_mut().poll(&mut slow_cx).is_ready());
        }
        c.acknowledge_output();
        for r in 4..6 {
            round(r, &mut [&mut a, &mut b, &mut c]);
        }
        assert_eq!(failed.0.load(SeqCst), 0);
        d.results.consumer.retry();
        assert_eq!(failed.0.load(SeqCst), 1);
        assert!(retry_credit.as_mut().poll(&mut fail_cx).is_ready());
    }
    d.acknowledge_output();
    assert_eq!(d.process.revision(), 1);
    println!(
        "{}",
        json!({"kind":"retry","owner":"d","revision":1,"stale_rejected":true})
    );
    for r in 6..9 {
        round(r, &mut [&mut a, &mut b, &mut c, &mut d]);
    }
    {
        let mut credit = pin!(d.results.feed.ready());
        assert!(credit.as_mut().poll(&mut fail_cx).is_pending());
        let sink = &mut d.results.consumer;
        let (late, value) = sink.pending.take().unwrap();
        sink.sub.cancellation().cancel();
        assert_eq!(failed.0.load(SeqCst), 2);
        assert!(credit.as_mut().poll(&mut fail_cx).is_ready());
        assert!(matches!(
            sink.sub.settle(&late, Some(value)),
            Err(Error::Closed)
        ));
        assert_eq!(sink.sub.cursor(), Some(3));
        assert!(sink.sub.watch().is_none());
    }
    let late_id = d.process.pending_delivery().unwrap().0;
    d.process.cancel();
    assert!(matches!(
        d.process.acknowledge(&late_id),
        Err(Error::Closed)
    ));
    assert!(d.process.pending_delivery().is_none());
    assert!(d.process.apply(4, "", "").unwrap_err().contains("closed"));
    println!(
        "{}",
        json!({"kind":"cancel","owner":"d","committed":4,"acknowledged":3,"late_rejected":true})
    );
    for r in 9..12 {
        round(r, &mut [&mut a, &mut b, &mut c]);
    }
    for (owner, n) in [(&mut a, 12), (&mut b, 12), (&mut c, 9), (&mut d, 4)] {
        assert_eq!(owner.process.revision(), n);
        assert_eq!(owner.results.feed.revision(), n);
        owner.replay(&program);
        owner.process.cancel();
    }
}
