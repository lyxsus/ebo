//! Run with cargo run -p ebo-runtime --example observe_live
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, encode, execution::Execution, parallel::{Plan, Policy}};
use std::{thread, time::Duration};

fn observe(run: impl FnOnce(&Execution)) {
    let journal = Execution::new();
    let stream = journal.clone();
    let reader = thread::spawn(move || {
        let mut cursor = 0;
        loop {
            let batch = stream.read(cursor, Duration::from_secs(1));
            for event in batch.events {
                cursor = event.sequence;
                println!("{} task={} {:?} {:?} deps={:?} worker={:?} {:?}",
                    cursor, event.task, event.kind, event.phase,
                    event.dependencies, event.worker, event.work);
            }
            if batch.closed {
                break;
            }
        }
    });
    run(&journal);
    reader.join().unwrap();
}

fn main() {
    observe(|journal| {
        let source = "...std::prelude. pick(n) = if(n == 0, 42, 1 / n). result = pick(0).";
        let program = Program::link(Source::new("lazy.ebo", source), |_, _| panic!()).unwrap();
        let mut deny = |_: &str, _: &str| Err("unexpected read".into());
        let mut result = Engine::new(&program, &mut deny)
            .run_observed(Some("result"), true, journal).unwrap();
        assert_eq!(encode(result.values.remove(0).1).unwrap(), 42);
    });
    observe(|journal| {
        let source = "shared = 42. left = shared + 2. right = shared * shared. result = left + right.";
        let plan = Plan::compile("diamond.ebo", source, "result").unwrap();
        let run = plan.run_observed(2, Policy::Cpu, journal).unwrap();
        assert_eq!(run.value, 1808);
        assert!(run.sequential_match);
    });
}
