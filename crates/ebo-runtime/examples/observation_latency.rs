//! A one-clock bound on start to visible local work. The reader keeps the
//! only resource read blocked until a real start event has been observed.
//! Run with cargo run --release -p ebo-runtime --example observation_latency
use ebo_modules::{Program, Source};
use ebo_runtime::program::{
    Engine, encode,
    execution::{Execution, Kind, Phase},
};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn main() {
    const SOURCE: &str = r#"...std::prelude.
...std::rdf::prelude.
result = count(triples(snapshot(load("fixture.ttl"))))."#;
    const WAIT: Duration = Duration::from_secs(10);
    let mut samples = Vec::new();
    for trial in 0..105 {
        let journal = Execution::new();
        let producer = journal.clone();
        let (start, ready) = mpsc::sync_channel(0);
        let (resume, gate) = mpsc::sync_channel(0);
        let worker = thread::spawn(move || {
            let program = Program::link(Source::new("latency.ebo", SOURCE), |_, _| {
                panic!("unexpected import")
            })
            .unwrap();
            let mut reads = 0;
            let mut read = |_: &str, path: &str| {
                reads += 1;
                gate.recv_timeout(WAIT).unwrap();
                Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
            };
            let mut engine = Engine::new(&program, &mut read);
            start.send(Instant::now()).unwrap();
            let mut result = engine
                .run_observed(Some("result"), true, &producer)
                .unwrap();
            assert_eq!(reads, 1);
            encode(result.values.remove(0).1).unwrap()
        });
        let since = ready.recv_timeout(WAIT).unwrap();
        let mut cursor = 0;
        loop {
            let batch = journal.read(cursor, WAIT);
            assert!(!batch.closed && !batch.events.is_empty());
            if batch
                .events
                .iter()
                .any(|event| event.kind == Kind::Binding && event.phase == Phase::Started)
            {
                let latency = since.elapsed().as_nanos();
                if trial >= 5 {
                    samples.push(latency);
                }
                break;
            }
            cursor = batch.events.last().unwrap().sequence;
        }
        resume.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), 1);
        let final_state = journal.read(0, Duration::ZERO);
        assert!(final_state.closed);
        assert_eq!(final_state.events.last().unwrap().phase, Phase::Completed);
    }
    println!("{}", serde_json::to_string(&samples).unwrap());
    samples.sort_unstable();
    eprintln!(
        "Median {} ns, p95 {} ns",
        (samples[49] + samples[50]) / 2,
        samples[94]
    );
}
