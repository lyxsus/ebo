//! Run with cargo run --locked --no-default-features -p ebo-runtime --example observe_m2
//! Each line is an actual journal event plus a synthetic local stream name.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    distributed::{Dispatch, Event, Grant},
    program::{
        Engine, Value, encode,
        execution::{Execution, Snapshot},
        live::{Process, Progress},
        offline_call_observed,
    },
    reactive::Receipt,
};
use serde_json::json;
use std::{thread, time::Duration};

fn deny(_: &str, _: &str) -> Result<Source, String> {
    panic!("unexpected host read")
}

fn link(source: &str) -> Program {
    Program::link(Source::new("demo.ebo", source), deny).unwrap()
}

fn stream(name: &'static str, run: impl FnOnce(&Execution)) {
    let journal = Execution::new();
    let reader = journal.clone();
    let subscriber = thread::spawn(move || {
        let mut view = Snapshot::default();
        loop {
            let batch = reader.read(view.sequence, Duration::from_secs(1));
            for event in &batch.events {
                println!("{}", json!({"stream": name, "event": event}));
            }
            view.apply(batch.events);
            if batch.closed {
                return view;
            }
        }
    });
    run(&journal);
    assert_eq!(subscriber.join().unwrap(), journal.snapshot());
}

fn main() {
    stream("map", |journal| {
        let program = link("...std::prelude. pub twice(xs) = map(x => x * 2, xs).");
        let input = Value::List((1..=4).map(Value::Integer).collect());
        let answer = offline_call_observed(&program, "twice", vec![input], journal).unwrap();
        assert_eq!(encode(answer).unwrap(), json!([2, 4, 6, 8]));
    });
    stream("reactive", |journal| {
        let program = link(r#"
            ...std::prelude.
            ...std::rdf::prelude.
            live = std::live.
            :: = <urn:test:>.
            source = snapshot(graph {}, incremental: true).
            items = pattern(?r, ?v) { ?r observed ?v. }.
            stream = live::subscribe(source, items, (initial: false)).
            read(e) = termInfo(e::added[0][1])::value.
            record(n, v) = (state:n+1, output:v).
            pub job = live::start(record, live::map(read,stream), (state:0,maxEvents:2)).
        "#);
        let mut reader = deny;
        let mut owner = Process::open_acknowledged(&program, "job", &mut reader).unwrap();
        assert!(owner.observe(journal));
        let add = "<urn:r1> <urn:test:observed> <urn:hit> .";
        let Progress::Pending(edit) = owner.begin(0, add, "").unwrap().step().unwrap() else {
            panic!("expected a pending handler")
        };
        drop(edit);
        assert_eq!(owner.revision(), 0);
        assert_eq!(owner.apply(0, add, "").unwrap(), Some(json!("urn:hit")));
        let (id, _) = owner.pending_delivery().unwrap();
        assert_eq!(owner.acknowledge(&id).unwrap(), Receipt::Accepted(1));
        owner.stop_observing();
    });
    distributed();
}

fn distributed() {
    let program = link(r#":: = <urn:k:>.
        ctx=snapshot(graph {a {p b; q c; t d}.}).
        all=pattern(?x){?x {p b; q c; t d}.}.
        compiled=compileQuery(ctx,all,[a],rounds:1).
        plan=place(compiled,[[one,3,2,2,1],[two,6,2,2,1],[three,5,2,2,1]],replicas:2,failures:1)."#);
    let mut reader = deny;
    let mut engine = Engine::new(&program, &mut reader);
    let Value::Deployment(plan) = engine.select("plan").unwrap() else { panic!() };
    let Value::Snapshot(view) = engine.select("ctx").unwrap() else { panic!() };
    let grant = Grant {
        grants: plan.sites().iter().map(|s| (s.name.clone(), s.allowed)).collect(),
        ..Grant::default()
    };
    let mut checkpoint = None;
    stream("first", |journal| {
        let mut job = plan.start_observed(&view, &grant, journal).unwrap();
        let Dispatch::Send(mut requests) = job.dispatch().unwrap() else { panic!() };
        let request = requests.pop().unwrap();
        job.record(Event::Lost { request }).unwrap();
        let req = requests.pop().unwrap();
        let reply = job.shard(req.site).unwrap().respond(&req).unwrap();
        job.record(Event::Received { reply }).unwrap();
        checkpoint = Some(job.checkpoint().clone());
        job.cancel();
    });
    let saved = checkpoint.unwrap();
    stream("resume", |journal| {
        let mut job = plan.resume_observed(&view, &grant, &saved, journal).unwrap();
        while let Dispatch::Send(requests) = job.dispatch().unwrap() {
            for req in requests {
                let reply = job.shard(req.site).unwrap().respond(&req).unwrap();
                job.record(Event::Received { reply }).unwrap();
            }
        }
        assert_eq!(job.answer(), Some(&plan.query().reference(&view).unwrap()));
    });
}
