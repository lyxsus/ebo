//! Local placement parity for one unchanged, pure logical program.
use ebo_runtime::program::parallel::{Plan, Policy};
use serde_json::json;

const DIAMOND: &str = include_str!("../../../integration/placement-parity/diamond.ebo");

#[test]
fn local_sequential_and_parallel_placements_agree_on_exact_integer_result() {
    let plan = Plan::compile(
        "integration/placement-parity/diamond.ebo",
        DIAMOND,
        "result",
    )
    .unwrap();

    assert_eq!(plan.tasks().len(), 4);
    let base_consumers: Vec<_> = plan
        .tasks()
        .iter()
        .filter(|task| task.reads.iter().any(|dependency| dependency == "base"))
        .map(|task| task.name.as_str())
        .collect();
    assert_eq!(base_consumers, ["left", "right"]);

    for workers in [1, 2] {
        let run = plan.run(workers, Policy::Cpu).unwrap();
        assert!(run.sequential_match);
        assert_eq!(run.value, json!({"left": 44, "right": 1764, "total": 1808}));
        assert_eq!(run.trace.len(), 4);
        assert_eq!(
            run.trace
                .iter()
                .filter(|event| event.name == "base")
                .count(),
            1
        );
    }
}

#[test]
fn local_cpu_preserves_exact_binary_fractions() {
    let source = include_str!("../../../integration/placement-parity/float.ebo");
    let plan = Plan::compile("integration/placement-parity/float.ebo", source, "result").unwrap();
    let run = plan.run(2, Policy::Cpu).unwrap();
    assert!(run.sequential_match);
    // Every intermediate is exactly representable. The tolerance is zero.
    assert_eq!(run.value.as_f64().unwrap().to_bits(), 0.4375_f64.to_bits());
}

#[test]
fn projection_retry_preserves_accepted_fragments_and_rejects_late_reply() {
    use ebo_modules::{Program, Source};
    use ebo_runtime::{
        distributed::{Dispatch, Event, Grant},
        program::{Engine, Value},
    };

    let path = "integration/placement-parity/projection.ebo";
    let source = include_str!("../../../integration/placement-parity/projection.ebo");
    let program = Program::link(Source::new(path, source), |_, _| panic!()).unwrap();
    let mut read = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut read);
    let Value::Deployment(plan) = engine.select("plan").unwrap() else {
        panic!("expected a deployment");
    };
    let Value::Snapshot(view) = engine.select("ctx").unwrap() else {
        panic!("expected a snapshot");
    };
    let mut grant = Grant {
        grants: plan
            .sites()
            .iter()
            .map(|s| (s.name.clone(), s.allowed))
            .collect(),
        ..Grant::default()
    };
    let mut job = plan.start(&view, &grant).unwrap();
    grant.grants.clear();
    assert!(plan.start(&view, &grant).is_err());

    let Dispatch::Send(mut requests) = job.dispatch().unwrap() else {
        panic!("expected a worker batch");
    };
    assert_eq!(requests.len(), 2);
    let lost = requests.pop().unwrap();
    let late = job.shard(lost.site).unwrap().respond(&lost).unwrap();
    let kept = requests.pop().unwrap();
    let reply = job.shard(kept.site).unwrap().respond(&kept).unwrap();
    let accepted = Event::Received { reply };
    assert!(job.record(accepted.clone()).unwrap());
    assert!(
        job.record(Event::Lost {
            request: lost.clone()
        })
        .unwrap()
    );

    let Dispatch::Send(retries) = job.dispatch().unwrap() else {
        panic!("expected a retry");
    };
    let before = job.checkpoint().clone();
    assert!(!job.record(accepted).unwrap());
    assert!(job.record(Event::Received { reply: late }).is_err());
    assert_eq!(job.checkpoint(), &before);
    assert!(job.answer().is_none());
    assert_eq!(
        retries.iter().fold(0, |mask, request| mask | request.mask),
        lost.mask
    );
    for request in retries {
        assert_eq!(request.mask & kept.mask, 0);
        assert_ne!(request.site, lost.site);
        assert_eq!(request.attempt, 2);
        let reply = job.shard(request.site).unwrap().respond(&request).unwrap();
        assert!(job.record(Event::Received { reply }).unwrap());
    }
    let Dispatch::Done(report) = job.dispatch().unwrap() else {
        panic!("expected the completed projection");
    };
    assert_eq!(
        report["answer"],
        json!(plan.query().reference(&view).unwrap())
    );
}
