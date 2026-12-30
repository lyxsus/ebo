use ebo_modules::{Program, Source};
use ebo_runtime::program::{
    Engine, Value, encode, offline_call, offline_call_observed,
    execution::{Execution, Kind, Phase, Snapshot, Work},
};
use std::{sync::mpsc, thread, time::Duration};

fn link(source: &str) -> Program {
    Program::link(Source::new("observe.ebo", source), |_, _| panic!("unexpected import")).unwrap()
}

#[test]
fn host_sees_an_ordinary_run_before_its_only_read_can_finish() {
    let source = r#"...std::prelude. ...std::rdf::prelude. result = count(triples(snapshot(load("private-marker.ttl"))))."#;
    let journal = Execution::new();
    let (entered, running) = mpsc::channel();
    let (resume, waiting) = mpsc::channel();
    let worker_journal = journal.clone();
    let worker = thread::spawn(move || {
        let program = link(source);
        let mut reads = 0;
        let mut read = |_: &str, path: &str| {
            reads += 1;
            entered.send(()).unwrap();
            waiting.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
        };
        let result = Engine::new(&program, &mut read)
            .run_observed(Some("result"), true, &worker_journal);
        assert_eq!(reads, 1);
        encode(result.unwrap().values.remove(0).1).unwrap()
    });
    running.recv_timeout(Duration::from_secs(10)).unwrap();
    let live = journal.read(0, Duration::ZERO);
    assert!(!live.closed);
    assert!(live.events.iter().any(|e| e.kind == Kind::Binding && e.phase == Phase::Started));
    resume.send(()).unwrap();
    let actual = worker.join().unwrap();
    let program = link(source);
    let mut read = |_: &str, path: &str| Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."));
    let mut report = Engine::new(&program, &mut read).run_checked(Some("result")).unwrap();
    assert_eq!(actual, 1);
    assert_eq!(actual, encode(report.values.remove(0).1).unwrap());
    let all = journal.read(0, Duration::ZERO);
    assert!(all.closed);
    assert_eq!(all.events.last().unwrap().phase, Phase::Completed);
    assert!(all.events.iter().all(|event| event.work == Work::Unknown));
    assert!(!serde_json::to_string(&all.events).unwrap().contains("private-marker"));
    let mut replay = Snapshot::default();
    replay.apply(all.events.iter().rev().cloned());
    replay.apply(all.events);
    assert_eq!(replay, journal.snapshot());
}

#[test]
fn host_call_has_unknown_work_and_preserves_lazy_recursion_and_failure() {
    let program = link("...std::prelude. pub walk(n) = if(n == 0, 42, walk(n - 1)). pub fail(n) = 1 / n.");
    for (name, arg) in [("walk", 30), ("fail", 0)] {
        let journal = Execution::new();
        let expected = offline_call(&program, name, vec![Value::Integer(arg)]);
        let observed = offline_call_observed(&program, name, vec![Value::Integer(arg)], &journal);
        match (expected, observed) {
            (Ok(a), Ok(b)) => assert_eq!(encode(a).unwrap(), encode(b).unwrap()),
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            _ => panic!("observation changed result disposition"),
        }
        let batch = journal.read(0, Duration::ZERO);
        assert!(batch.closed);
        assert_eq!(batch.events.last().unwrap().phase, if name == "walk" { Phase::Completed } else { Phase::Failed });
        assert!(batch.events.iter().all(|event| event.work == Work::Unknown));
    }
    let lazy = link("...std::prelude. pub pick(n) = if(n == 0, 42, 1 / n).");
    let actual = offline_call_observed(&lazy, "pick", vec![Value::Integer(0)], &Execution::new()).unwrap();
    assert_eq!(encode(actual).unwrap(), 42);
}

#[test]
fn cache_hit_does_not_start_a_worker_or_reexecute_a_binding() {
    let program = link("result = 40 + 2.");
    let mut deny = |_: &str, _: &str| Err("unexpected read".into());
    let mut engine = Engine::new(&program, &mut deny);
    engine.run_checked(Some("result")).unwrap();
    let journal = Execution::new();
    let report = engine.run_observed(Some("result"), true, &journal).unwrap();
    assert_eq!(encode(report.values.into_iter().next().unwrap().1).unwrap(), 42);
    let binding = journal.read(0, Duration::ZERO).events.into_iter().filter(|e| e.kind == Kind::Binding).map(|e| e.phase).collect::<Vec<_>>();
    assert_eq!(binding, [Phase::Discovered, Phase::Reused]);
}

#[test]
fn repeated_use_links_to_the_same_physical_binding() {
    let program = link(r#"
        ...std::prelude. ...std::rdf::prelude.
        shared = snapshot(load("shared.ttl")).
        left = count(triples(shared)).
        right = count(triples(shared)).
    "#);
    let mut reads = 0;
    let mut read = |_: &str, path: &str| {
        reads += 1;
        Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
    };
    let journal = Execution::new();
    let report = Engine::new(&program, &mut read)
        .run_observed(None, true, &journal)
        .unwrap();
    assert_eq!(reads, 1);
    for target in ["left", "right"] {
        let (_, value) = report.values.iter().find(|(name, _)| name == target).unwrap();
        assert_eq!(encode(value.clone()).unwrap(), 1);
    }
    let shared = program.binding(program.module(0).locals["shared"]).statement.text_range();
    let snapshot = journal.snapshot();
    let hits: Vec<_> = snapshot.tasks.values().filter(|event| {
        event.phase == Phase::Reused
            && event.occurrence.is_some_and(|site| site.module == 0 && site.start == u32::from(shared.start()))
    }).collect();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].shared_work, hits[1].shared_work);
    let physical = &snapshot.tasks[&hits[0].shared_work.unwrap()];
    assert_eq!(physical.phase, Phase::Completed);
    assert_eq!(hits[0].occurrence, physical.occurrence);
}

#[test]
#[ignore = "opt-in timing run"]
fn measure_lifecycle_overhead() {
    use std::{fmt::Write, hint::black_box, time::Instant};

    for size in [1, 1024] {
        let mut source = String::new();
        for index in 0..size {
            writeln!(source, "value{index} = {index} + 42.").unwrap();
        }
        let program = link(&source);
        let trial = |observe| {
            let start = Instant::now();
            for _ in 0..50 {
                let mut deny = |_: &str, _: &str| Err("unexpected read".into());
                let mut engine = Engine::new(black_box(&program), &mut deny);
                let report = if observe {
                    engine.run_observed(None, true, &Execution::new())
                } else {
                    engine.run_checked(None)
                }.unwrap();
                black_box(report);
            }
            start.elapsed().as_nanos()
        };

        for observe in [false, true] {
            let mut deny = |_: &str, _: &str| Err("unexpected read".into());
            let mut engine = Engine::new(&program, &mut deny);
            let result = if observe {
                engine.run_observed(None, true, &Execution::new())
            } else {
                engine.run_checked(None)
            }.unwrap();
            assert_eq!(result.values.len(), size);
            for (name, value) in result.values {
                let index: i64 = name.strip_prefix("value").unwrap().parse().unwrap();
                assert_eq!(encode(value).unwrap(), index + 42);
            }
            trial(observe);
        }

        let mut off = Vec::new();
        let mut on = Vec::new();
        for repetition in 0..9 {
            if repetition % 2 == 0 {
                off.push(trial(false));
                on.push(trial(true));
            } else {
                on.push(trial(true));
                off.push(trial(false));
            }
        }
        println!("bindings={size} runs=50 off_ns={off:?} on_ns={on:?}");
    }
}

#[test]
fn observed_run_preserves_the_existing_read_cancellation_boundary() {
    use ebo_runtime::memory::{Allowance, Cancelled, read_scope, within};

    let program = link(r#"result = add(snapshot(load("base.ttl")), load("delta.ttl"))."#);
    let journal = Execution::new();
    let (scope, signal) = read_scope();
    let mut reads = 0;
    let mut read = |_: &str, path: &str| {
        reads += 1;
        assert!(signal.cancel());
        Ok(Source::new(path, "<urn:a> <urn:p> <urn:b> ."))
    };
    let (disposition, reason) = within(Allowance::default(), || {
        scope.run(|| {
            let error = Engine::new(&program, &mut read)
                .run_observed(Some("result"), true, &journal)
                .err()
                .unwrap();
            assert_eq!(error.code, "M009");
        })
    });
    assert_eq!(disposition, Err(Cancelled::Evaluator));
    assert_eq!(reason, None);
    assert_eq!(reads, 1);
    let outcome = journal.read(0, Duration::ZERO);
    assert!(outcome.closed);
    assert_eq!(outcome.events.last().unwrap().error_code, Some("M009"));
}

#[test]
#[ignore = "opt-in timing run"]
fn measure_dense_lifecycle_overhead() {
    use std::{fmt::Write, hint::black_box, time::Instant};

    const SIDE: usize = 64;
    let left = |row, column| (row + column) % 5;
    let right = |row, column| (2 * row + column) % 7;
    let mut source = String::from("...std::prelude. ...std::nn::prelude.\n");
    for (name, cell) in [("left", left as fn(usize, usize) -> usize), ("right", right)] {
        write!(source, "{name} = Float32[").unwrap();
        for row in 0..SIDE {
            if row != 0 {
                source.push(',');
            }
            source.push('[');
            for column in 0..SIDE {
                if column != 0 {
                    source.push(',');
                }
                write!(source, "{}", cell(row, column)).unwrap();
            }
            source.push(']');
        }
        source.push_str("].\n");
    }
    source.push_str("result = toList(left @ right).");
    let program = link(&source);

    let run = |observe| {
        let mut deny = |_: &str, _: &str| Err("unexpected read".into());
        let mut engine = Engine::new(black_box(&program), &mut deny);
        if observe {
            engine.run_observed(Some("result"), true, &Execution::new())
        } else {
            engine.run_checked(Some("result"))
        }
        .unwrap()
    };
    for observe in [false, true] {
        let matrix = encode(run(observe).values.remove(0).1).unwrap();
        let rows = matrix.as_array().unwrap();
        assert_eq!(rows.len(), SIDE);
        for (row, actual) in rows.iter().enumerate() {
            let actual = actual.as_array().unwrap();
            assert_eq!(actual.len(), SIDE);
            for (column, element) in actual.iter().enumerate() {
                let expected: usize = (0..SIDE)
                    .map(|k| left(row, k) * right(k, column))
                    .sum();
                assert_eq!(element.as_f64().unwrap(), expected as f64);
            }
        }
    }
    let trial = |observe| {
        let start = Instant::now();
        for _ in 0..10 {
            black_box(run(observe));
        }
        start.elapsed().as_nanos()
    };
    let mut off = Vec::new();
    let mut on = Vec::new();
    for repeat in 0..9 {
        if repeat % 2 == 0 {
            off.push(trial(false));
            on.push(trial(true));
        } else {
            on.push(trial(true));
            off.push(trial(false));
        }
    }
    println!("dense_side={SIDE} runs=10 off_ns={off:?} on_ns={on:?}");
}
