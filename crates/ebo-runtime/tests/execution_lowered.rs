use ebo_runtime::program::{
    execution::{Execution, Kind, Phase, Work, WorkUnit},
    parallel::remote,
};
use serde_json::json;

#[test]
fn lowered_bodies_are_opt_in_and_tail_transfer_is_not_a_receipt() {
    let source = "...std::prelude. pub walk(n) = if(n == 0, 42, walk(n-1)).";
    let plain = Execution::new();
    let deep = Execution::with_lowered_calls(None);
    let expected = remote::call(source, "walk", vec![json!(12)], None).unwrap();
    assert_eq!(expected, 42);
    for log in [&plain, &deep] {
        let value = remote::call(source, "walk", vec![json!(12)], Some(log)).unwrap();
        assert_eq!(value, expected);
        let snapshot = log.snapshot();
        assert_eq!(snapshot.tasks[&0].phase, Phase::Completed);
        assert!(snapshot.tasks.values().all(|e| e.work == Work::Unknown));
    }
    assert!(
        plain
            .snapshot()
            .tasks
            .values()
            .all(|e| e.backend != Some("compact"))
    );
    let state = deep.snapshot();
    let calls = state
        .tasks
        .values()
        .filter(|e| e.backend == Some("compact"))
        .collect::<Vec<_>>();
    assert!(calls.len() >= 2, "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|e| e.kind == Kind::Call && e.occurrence.is_some() && e.parent.is_some())
    );
    assert!(calls.iter().any(|e| e.phase == Phase::Transferred));
    assert!(!calls.iter().any(|e| e.phase == Phase::Accepted));
}

#[test]
fn map_children_are_scoped_and_failures_keep_the_original_diagnostic() {
    let source = "...std::prelude. pub applyAll(xs) = map(x => 1 / x, xs).";
    let values = vec![json!([1, 2, 0, 4])];
    let expected = remote::call(source, "applyAll", values.clone(), None).unwrap_err();
    let log = Execution::with_lowered_calls(None);
    let error = remote::call(source, "applyAll", values, Some(&log)).unwrap_err();
    assert_eq!(error, expected);
    let snapshot = log.snapshot();
    assert_eq!(snapshot.tasks[&0].phase, Phase::Failed);
    let map = snapshot
        .tasks
        .values()
        .find(|e| e.kind == Kind::NativeMap)
        .unwrap();
    assert_eq!(map.phase, Phase::Failed);
    assert_eq!(
        map.work,
        Work::Exact {
            unit: WorkUnit::MapItems,
            accepted: 2,
            total: 4
        }
    );
    let calls = snapshot
        .tasks
        .values()
        .filter(|e| e.parent == Some(map.task))
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3, "only demanded elements enter the evaluator");
    assert_eq!(calls[2].phase, Phase::Failed);
}
