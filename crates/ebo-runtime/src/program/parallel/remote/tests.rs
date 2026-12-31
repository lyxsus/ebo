use super::*;
use crate::program::execution::{Kind, Phase};
use serde_json::json;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

const SOURCE: &str =
    "shared = 42. left = shared + 2. right = shared * shared. result = left + right.";

#[derive(Default)]
struct Host {
    issued: Mutex<Vec<usize>>,
    verified: Mutex<Vec<usize>>,
    corrupt: bool,
    cancel: AtomicBool,
}

impl Placement for Host {
    fn dispatch(&self, _: usize, task: usize, inputs: &[Json]) -> Result<Json, String> {
        assert!(self.issued.lock().unwrap().iter().all(|id| *id != task));
        let p = Plan::compile("pinned.ebo", SOURCE, "result")?;
        self.issued.lock().unwrap().push(task);
        let log = Execution::new();
        let value = p.evaluate_remote(task, inputs.to_vec(), Some(&log))?;
        assert!(log.read(0, std::time::Duration::ZERO).closed);
        if self.corrupt && task == 1 {
            return Ok(json!(41));
        }
        Ok(value)
    }
    fn verified(&self, task: usize, _: &Json) -> Result<(), String> {
        self.verified.lock().unwrap().push(task);
        Ok(())
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

#[test]
fn remote_placement_uses_the_real_diamond_and_independent_reference() {
    let p = Plan::compile("pinned.ebo", SOURCE, "result").unwrap();
    let host = Host::default();
    let log = Execution::new();
    let run = p.run_remote(2, &host, Some(&log)).unwrap();
    assert_eq!(run.value, 1808);
    assert!(run.sequential_match);
    assert_eq!(run.value, p.run(2, Policy::Cpu).unwrap().value);
    assert!(run.trace.iter().all(|e| e.backend == "remote_cpu"));
    let mut accepted = host.verified.into_inner().unwrap();
    accepted.sort_unstable();
    assert_eq!(accepted, [1, 2, 3, 4]);
    let view = log.snapshot();
    assert_eq!(view.tasks[&4].dependencies, [2, 3]);
    assert_eq!(view.tasks[&1].phase, Phase::Completed);
    assert_eq!(view.tasks[&5].kind, Kind::Reference);
}

#[test]
fn forged_work_cannot_unlock_dependents_and_cancellation_stops_placement() {
    let p = Plan::compile("pinned.ebo", SOURCE, "result").unwrap();
    let host = Host {
        corrupt: true,
        ..Default::default()
    };
    let log = Execution::new();
    let err = p.run_remote(3, &host, Some(&log)).err().unwrap();
    assert!(err.contains("disagrees"));
    assert_eq!(log.snapshot().tasks[&1].phase, Phase::Failed);
    assert_eq!(*host.issued.lock().unwrap(), [1]);
    assert!(host.verified.lock().unwrap().is_empty());
    host.cancel.store(true, Ordering::Release);
    let log = Execution::new();
    assert!(p.run_remote(2, &host, Some(&log)).is_err());
    assert_eq!(log.snapshot().tasks[&0].phase, Phase::Cancelled);
    assert_eq!(*host.issued.lock().unwrap(), [1]);
}

#[test]
fn validate_transfer_and_dependency_shapes() {
    let p = Plan::compile("pinned.ebo", SOURCE, "result").unwrap();
    for (task, values) in [
        (0, vec![]),
        (5, vec![]),
        (2, vec![]),
        (1, vec![json!(2)]),
        (2, vec![json!(0.5)]),
    ] {
        assert!(p.evaluate_remote(task, values, None).is_err());
    }
    assert!(validate_values(&vec![Json::Null; 257]).is_err());
    assert!(validate_values(&[json!("a".repeat(MAX_BYTES))]).is_err());
    assert_eq!(p.evaluate_remote(2, vec![json!(4)], None).unwrap(), 6);
}

#[test]
fn host_function_keeps_recursion_lazy_failure_and_no_read_authority() {
    let text = "...std::prelude. pub walk(n) = if(n == 0, 9, walk(n - 1)). pub bad(n) = 1 / n.";
    let log = Execution::new();
    assert_eq!(call(text, "walk", vec![json!(12)], Some(&log)).unwrap(), 9);
    // A lowered tail loop need not re-enter the outer invocation API.
    // Check the actual host boundary and a distinct nested native map.
    let snapshot = log.snapshot();
    let entry = snapshot
        .tasks
        .values()
        .find(|e| e.kind == Kind::Call && e.parent == Some(0))
        .unwrap();
    assert_eq!(entry.phase, Phase::Completed);
    assert_eq!(snapshot.tasks[&0].phase, Phase::Completed);
    let mapped = Execution::new();
    assert_eq!(
        call(
            "...std::prelude. pub safe(n) = if(n == 0, map(x => x+1, [n,2,3]), 1/n).",
            "safe",
            vec![json!(0)],
            Some(&mapped)
        )
        .unwrap(),
        json!([1, 3, 4])
    );
    let nested = mapped.snapshot();
    let map = nested
        .tasks
        .values()
        .find(|e| e.kind == Kind::NativeMap)
        .unwrap();
    assert_eq!(map.phase, Phase::Completed);
    assert_eq!(nested.tasks[&map.parent.unwrap()].kind, Kind::Call);
    let failure = call(text, "bad", vec![json!(0)], None).unwrap_err();
    assert_eq!(
        failure,
        call(text, "bad", vec![json!(0)], Some(&Execution::new())).unwrap_err()
    );
    let text = r#"...std::prelude. ...std::rdf::prelude. pub read(x) = count(triples(snapshot(load(x))))."#;
    assert!(call(text, "read", vec![json!("private-marker.ttl")], None).is_err());
    assert!(
        call(
            r#"x = src::"no.ebo". pub read(n) = x::read(n)."#,
            "read",
            vec![json!(0)],
            None
        )
        .is_err()
    );
}
