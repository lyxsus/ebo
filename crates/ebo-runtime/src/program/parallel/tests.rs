use super::*;
use serde_json::json;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

fn plan(source: &str) -> Plan {
    Plan::compile("local.ebo", source, "result").unwrap()
}

fn reference(program: &Program) -> Result<Json, String> {
    let mut deny = |_: &str, _: &str| Err("no host authority".into());
    let mut engine = Engine::new(program, &mut deny);
    let mut report = engine
        .run_checked(Some("result"))
        .map_err(|e| e.to_string())?;
    encode(report.values.remove(0).1)
}

#[test]
fn diamond_keeps_one_shared_node_and_the_two_workers_reach_a_barrier() {
    let p =
        plan("shared = 6 * 7. left = shared + 2. right = shared * shared. result = left + right.");
    let barrier = (Mutex::new(BTreeSet::new()), Condvar::new());
    let run = p
        .checked(2, Policy::Cpu, &|name| {
            if matches!(name, "left" | "right") {
                let mut arrived = barrier.0.lock().unwrap();
                arrived.insert(thread::current().name().unwrap().to_owned());
                barrier.1.notify_all();
                // Fail a serial implementation without hanging the test process.
                let (_guard, timeout) = barrier
                    .1
                    .wait_timeout_while(arrived, Duration::from_secs(5), |a| a.len() < 2)
                    .unwrap();
                assert!(!timeout.timed_out());
            }
        }, None)
        .unwrap();
    assert_eq!(run.value, 1808);
    let [shared, left, right, result] = &run.trace[..] else {
        panic!("expected diamond")
    };
    assert_eq!(shared.name, "shared");
    assert_ne!(left.worker, right.worker);
    assert!(left.start_ns.max(right.start_ns) < left.end_ns.min(right.end_ns));
    assert!(shared.end_ns <= left.start_ns.min(right.start_ns));
    assert!(result.start_ns >= left.end_ns.max(right.end_ns));
    assert_eq!(p.tasks[2].reads, ["shared"]);
}

#[test]
fn unsupported_demands_are_refused_before_scheduling() {
    for (source, reason) in [
        ("...std::prelude. result = observe(\"camera\").", "call"),
        ("...std::prelude. result = if(true, 7, 1 / 0).", "call"),
        ("result = false & (1 / 0 == 2).", "short-circuit"),
        ("result = missing + 2.", "unknown"),
        ("result = data::(field).", "unsupported"),
        ("result = (x => x)(2).", "dynamic"),
        (
            "...std::prelude. sum(v) = 7. result = sum([1]).",
            "shadowed",
        ),
        ("a = b + 1. b = a + 2. result = a.", "cycle"),
        (
            "result = 1. observe(\"external\").",
            "expected a definition",
        ),
        ("result = import(\"./foreign.ebo\").", "cannot import"),
    ] {
        let error = Plan::compile("local.ebo", source, "result")
            .err()
            .expect(source);
        assert!(error.contains(reason), "{source}: {error}");
    }
    for source in [
        "...std::prelude. result = if(true, 7, 1 / 0).",
        "result = false & (1 / 0 == 2).",
    ] {
        assert!(reference(&plan::link("local.ebo", source).unwrap()).is_ok());
    }
}

#[test]
fn diagnostics_follow_sequential_demand_order_even_if_workers_race() {
    for expr in ["zero + wrong", "wrong + zero"] {
        let p = plan(&format!(
            "...std::prelude. zero = 1 / 0. wrong = sum([true]). result = {expr}."
        ));
        let expected = reference(&p.program).unwrap_err();
        for workers in [1, 2, 4] {
            assert_eq!(p.run(workers, Policy::Cpu).err().unwrap(), expected);
        }
    }
}

#[test]
fn strict_transfer_preserves_record_keys_and_refuses_rounding() {
    let p = plan(
        "dormant = 1 / 0. x = (type: -2, values: [true, \"ok\"], data: 9007199254740993). result = x.",
    );
    let run = p.run(2, Policy::Auto).unwrap();
    assert_eq!(run.trace.len(), 2);
    assert_eq!(
        run.value,
        json!({"type": -2, "values":[true, "ok"], "data": 9007199254740993i64})
    );
    for source in [
        "x = 1 / 2. result = x * 2.",
        "x = 9223372036854775808. result = x - 1.",
    ] {
        let p = plan(source);
        assert!(reference(&p.program).is_ok());
        assert!(p.run(2, Policy::Cpu).err().unwrap().contains("nonportable"));
    }
}

#[test]
fn runtime_admission_and_rejection_preserve_axis_identity() {
    let src = "...std::tensor::prelude. a = weighted([\"x\"], [\"q\"], [[2]], Natural). b = weighted([\"q\"], [\"z\"], [[1]], Natural). product = contract(a, b, Natural). result = values(product).";
    let p = plan(src);
    for n in [0, MAX_WORKERS + 1] {
        assert!(p.run(n, Policy::Cpu).is_err());
    }
    let run = p.run(2, Policy::Auto).unwrap();
    assert_eq!(run.value, json!([[2]]));
    let event = &run.trace[2];
    assert_eq!(event.backend, "cpu");
    assert!(event.note.as_ref().unwrap().contains("binary"));
    assert!(p.run(2, Policy::Metal).err().unwrap().contains("binary"));
    let wrong = plan(&src.replace("b = weighted([\"q\"]", "b = weighted([\"other\"]"));
    assert_eq!(
        wrong.run(2, Policy::Cpu).err().unwrap(),
        reference(&wrong.program).unwrap_err()
    );
}

#[test]
fn shared_snapshot_axes_survive_transfer_but_two_calls_cannot_align() {
    let src = r#"
        ...std::tensor::prelude.
        ...std::rdf::prelude.
        :: = <urn:p:>.
        requests = graph { ::o ::depot ::a. ::o ::needs ::cable. }.
        first = snapshot(requests).
        second = first.
        orders = [::o].
        a = transpose(incidence(first, ::depot, orders, [::a])).
        b = incidence(second, ::needs, orders, [::cable]).
        c = contract(a, b, Natural).
        pub result = values(c).
    "#;
    assert_eq!(plan(src).run(3, Policy::Cpu).unwrap().value, json!([[1]]));
    let p = plan(&src.replace("second = first.", "second = snapshot(requests)."));
    let expected = reference(&p.program).unwrap_err();
    assert!(expected.contains("snapshot mismatch"), "{expected}");
    let source = &p.program.module(0).source;
    // Inspect the scheduler itself, independently of the subsequent reference check.
    let err = execute(
        p.tasks(),
        &source.location,
        source.text(),
        3,
        Policy::Cpu,
        &|_| {},
        BTreeMap::new(),
        None,
    )
    .err()
    .unwrap();
    assert_eq!(err, expected);
}

#[test]
fn literal_graph_transfer_preserves_blanks_and_duplicate_ranges() {
    use crate::program::Value;
    use crate::view::Data;
    let dataset = ebo_data::Dataset::parse(":: = <urn:x:>. _:b p o. _:b p o.").unwrap();
    let graph = Value::Graph(Data::new("fixture".into(), dataset.clone()).into());
    let wire = Wire::pack(graph).unwrap();
    let triple = dataset.default_graph().triples().next().unwrap();
    for _ in 0..2 {
        let Value::Graph(copy) = wire.value().unwrap() else {
            panic!()
        };
        let ranges = copy.dataset.default_graph().origins(triple);
        assert_eq!(ranges, dataset.default_graph().origins(triple));
        assert_eq!(ranges.len(), 2);
    }
}

#[test]
fn no_graph_acquisition_spreads_or_proof_transport() {
    for source in [
        "...std::rdf::prelude. result = snapshot(\"data.ttl\").",
        "...std::rdf::prelude. result = snapshot(graph { ...other. }).",
        "...std::rdf::prelude. result = snapshot(graph { s p o. }).",
        "...std::rdf::prelude. result = snapshot(graph {}, infer: subclass).",
        "...std::tensor::prelude. result = contract(a, b, Provenance).",
    ] {
        assert!(
            Plan::compile("local.ebo", source, "result").is_err(),
            "{source}"
        );
    }
}

mod portable;

// Use task identities and terminal phases as the oracle. Verify the
// historical event at each cursor, including events from idle workers.
fn assert_scheduled_progress(journal: &Execution, total: usize, expected: usize) {
    let batch = journal.read(0, Duration::ZERO);
    assert!(batch.closed);
    let mut completed = BTreeSet::new();
    for event in &batch.events {
        if event.kind != Kind::Scheduled {
            continue;
        }
        if event.phase == Phase::Completed {
            assert!(completed.insert(event.task));
        }
        assert_eq!(
            event.work,
            Work::Exact {
                unit: WorkUnit::ScheduledTasks,
                accepted: completed.len(),
                total,
            },
            "scheduled task {} at {:?}",
            event.task,
            event.phase
        );
    }
    assert_eq!(completed.len(), expected);
    let mut replay = execution::Snapshot::default();
    replay.apply(batch.events.iter().rev().cloned());
    replay.apply(batch.events);
    assert_eq!(replay, journal.snapshot());
}

#[test]
fn observed_workers_start_before_barrier_release_and_keep_the_plan_edges() {
    let source = "shared = 42. left = shared + 2. right = shared * shared. result = left + right.";
    let journal = Execution::new();
    let subscriber = journal.clone();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let worker = thread::spawn(move || {
        plan(source)
            .checked(
                2,
                Policy::Cpu,
                &|name| {
                    if matches!(name, "left" | "right") {
                        released.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                },
                Some(&journal),
            )
            .unwrap()
            .value
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut cursor = 0;
    let mut lanes = BTreeSet::new();
    while lanes.len() < 2 && Instant::now() < deadline {
        let batch = subscriber.read(cursor, deadline.saturating_duration_since(Instant::now()));
        for event in batch.events {
            cursor = event.sequence;
            if event.phase == Phase::Started && matches!(event.task, 2 | 3) {
                lanes.insert(event.worker.unwrap());
            }
        }
        assert!(!batch.closed);
    }
    assert_eq!(lanes.len(), 2);
    release.send(()).unwrap();
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), 1808);

    assert_scheduled_progress(&subscriber, 4, 4);
    let snapshot = subscriber.snapshot();
    assert!(snapshot.tasks[&1].dependencies.is_empty());
    assert_eq!(snapshot.tasks[&2].dependencies, [1]);
    assert_eq!(snapshot.tasks[&3].dependencies, [1]);
    assert_eq!(snapshot.tasks[&4].dependencies, [2, 3]);
    assert_eq!(snapshot.tasks[&4].work, Work::Exact { unit: WorkUnit::ScheduledTasks, accepted: 4, total: 4 });
    assert_eq!(snapshot.tasks[&5].kind, Kind::Reference);
    assert_eq!(snapshot.tasks[&5].phase, Phase::Completed);
}

#[test]
fn observed_parallel_failure_keeps_dependents_unfinished() {
    let p = plan("bad = 1 / 0. result = bad + 2.");
    let journal = Execution::new();
    let expected = p.run(2, Policy::Cpu).err().unwrap();
    assert_eq!(p.run_observed(2, Policy::Cpu, &journal).err().unwrap(), expected);
    let snapshot = journal.snapshot();
    assert_eq!(snapshot.tasks[&0].phase, Phase::Failed);
    assert_eq!(snapshot.tasks[&1].phase, Phase::Failed);
    assert_eq!(snapshot.tasks[&2].phase, Phase::Skipped);
    assert_eq!(snapshot.tasks[&3].phase, Phase::Failed);
    assert_scheduled_progress(&journal, 2, 0);
}

#[test]
fn failed_and_skipped_tasks_keep_the_accepted_prefix() {
    let p = plan("first = 42. bad = first / 0. result = bad + 2.");
    let journal = Execution::new();
    let expected = p.run(1, Policy::Cpu).err().unwrap();
    assert_eq!(
        p.run_observed(1, Policy::Cpu, &journal).err().unwrap(),
        expected
    );
    let snapshot = journal.snapshot();
    assert_eq!(snapshot.tasks[&1].phase, Phase::Completed);
    assert_eq!(snapshot.tasks[&2].phase, Phase::Failed);
    assert_eq!(snapshot.tasks[&3].phase, Phase::Skipped);
    assert_scheduled_progress(&journal, 3, 1);
}
