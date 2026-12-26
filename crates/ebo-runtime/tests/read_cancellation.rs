//! Cancellation crosses the public runtime facade and the memory leaf.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    memory::{Allowance, Cancelled, checkpoint, read_scope, within},
    program::{Engine, Value, offline_calls},
};
use std::{thread, time::Duration};

fn allowances() -> [Allowance; 2] {
    [
        Allowance::default(),
        Allowance {
            time: Some(Duration::from_secs(60)),
            bytes: Some(128 << 20),
        },
    ]
}

#[test]
fn evaluator_stops_between_graph_reads_and_the_worker_recovers() {
    let program = Program::link(
        Source::new(
            "read.ebo",
            r#"result = add(snapshot(load("base.ttl")), load("delta.ttl"))."#,
        ),
        |_, _| panic!(),
    )
    .unwrap();
    for allowance in allowances() {
        let (scope, signal) = ebo_memory::read_scope();
        let mut reads = Vec::new();
        let mut reader = |_: &str, path: &str| {
            if reads.is_empty() {
                assert!(signal.cancel());
            }
            reads.push(path.to_owned());
            Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
        };
        let (outcome, why) = within(allowance, || {
            scope.run(|| {
                let e = Engine::new(&program, &mut reader)
                    .run_checked(Some("result"))
                    .err()
                    .unwrap();
                assert_eq!(e.code, "M009");
            })
        });
        assert_eq!(outcome, Err(Cancelled::Evaluator));
        assert_eq!(why, None);
        assert_eq!(reads, ["base.ttl"]);
        let (next, _) = read_scope();
        next.run(|| {
            assert!(!signal.cancel());
            let mut reader = |_: &str, path: &str| {
                reads.push(path.to_owned());
                Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
            };
            Engine::new(&program, &mut reader)
                .run_checked(Some("result"))
                .unwrap();
        })
        .unwrap();
        assert_eq!(reads, ["base.ttl", "base.ttl", "delta.ttl"]);
    }
}

#[test]
fn prepared_calls_stop_at_native_checks_then_reuse_the_same_engine() {
    let program = Program::link(
        Source::new(
            "query.ebo",
            "...std::prelude. pub walk(n) = if(n == 0, 42, walk(n - 1)).",
        ),
        |_, _| panic!(),
    )
    .unwrap();
    offline_calls(&program, |call| {
        for allowance in allowances() {
            for steps in [3, 10000] {
                let (scope, signal) = read_scope();
                let (result, why) = within(allowance, || {
                    scope.run(|| {
                        assert!(matches!(
                            call("walk", vec![Value::Integer(3)]).unwrap(),
                            Value::Integer(42)
                        ));
                        let host = signal.clone();
                        assert!(thread::spawn(move || host.cancel()).join().unwrap());
                        let e = call("walk", vec![Value::Integer(steps)]).err().unwrap();
                        assert_eq!(e.code, "M009");
                        assert_eq!(checkpoint(), Err(Cancelled::Evaluator));
                    })
                });
                assert_eq!(result, Err(Cancelled::Evaluator));
                assert_eq!(why, None);
                assert!(!signal.cancel());
                assert!(matches!(
                    call("walk", vec![Value::Integer(steps)]).unwrap(),
                    Value::Integer(42)
                ));
            }
        }
    })
    .unwrap();
}
