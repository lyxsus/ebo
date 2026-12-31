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

#[test]
fn entered_map_batches_and_compact_calls_account_for_every_item_once() {
    let source = "...std::prelude. pub twice(xs) = map(x => x * 2, xs).";
    // Exceed the ordinary typed-loop warmup without changing the JIT's
    // decision. The prefix length varies with runtime load.
    let size = 3072;
    let inputs = (0..size).collect::<Vec<_>>();
    let expected = json!(inputs.iter().map(|x| x * 2).collect::<Vec<_>>());
    let log = Execution::with_lowered_calls(None);
    let result = remote::call(source, "twice", vec![json!(inputs)], Some(&log)).unwrap();
    assert_eq!(result, expected);
    let state = log.snapshot();
    assert_eq!(state.omitted_tasks, 0);
    let map = state
        .tasks
        .values()
        .find(|e| e.kind == Kind::NativeMap)
        .unwrap();
    let exact = |accepted, total| Work::Exact {
        unit: WorkUnit::MapItems,
        accepted,
        total,
    };
    assert_eq!(map.phase, Phase::Completed);
    assert_eq!(map.work, exact(size, size));
    let mut count = 0;
    let mut compiled = 0;
    for event in state.tasks.values().filter(|e| e.parent == Some(map.task)) {
        match (event.kind, event.backend, event.phase) {
            (Kind::Call, Some("compact"), Phase::Completed) => count += 1,
            (Kind::Native, Some("cranelift"), Phase::Completed) => {
                let Work::Exact { accepted, .. } = event.work else {
                    panic!("missing batch size")
                };
                assert!(accepted > 0);
                assert_eq!(event.work, exact(accepted, accepted));
                compiled += accepted;
            }
            (Kind::Native, Some("cranelift"), Phase::Fallback) => {
                assert!(matches!(event.work, Work::Exact { accepted: 0, .. }));
            }
            _ => panic!("unexpected map child {event:?}"),
        }
    }
    assert_eq!(count + compiled, size);
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    assert!(compiled > 0, "expected the native loop after warmup");
    #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
    assert_eq!(compiled, 0);
}
#[test]
fn a_failed_native_map_attempt_does_not_claim_accepted_items() {
    let source = "...std::prelude. pub twice(xs) = map(x => x * 2, xs).";
    let count = 3072;
    let mut inputs = (0..count).map(|v| json!(v)).collect::<Vec<_>>();
    inputs.push(json!(null));
    let args = vec![json!(inputs)];
    let expected = remote::call(source, "twice", args.clone(), None).unwrap_err();
    let log = Execution::with_lowered_calls(None);
    let error = remote::call(source, "twice", args, Some(&log)).unwrap_err();
    assert_eq!(error, expected);
    let state = log.snapshot();
    assert_eq!(state.omitted_tasks, 0);
    let map = state
        .tasks
        .values()
        .find(|e| e.kind == Kind::NativeMap)
        .unwrap();
    assert_eq!(map.phase, Phase::Failed);
    assert_eq!(
        map.work,
        Work::Exact {
            unit: WorkUnit::MapItems,
            accepted: count,
            total: count + 1
        }
    );
    let mut fallbacks = 0;
    for batch in state
        .tasks
        .values()
        .filter(|e| e.parent == Some(map.task) && e.backend == Some("cranelift"))
    {
        assert_eq!(batch.phase, Phase::Fallback);
        assert!(matches!(batch.work, Work::Exact { accepted: 0, .. }));
        fallbacks += 1;
    }
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    assert!(fallbacks > 0);
    #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
    assert_eq!(fallbacks, 0);
}
