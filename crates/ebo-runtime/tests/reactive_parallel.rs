//! A concrete schedule witness for lean/Ebo/Reactive.lean. Run this test with
//! --nocapture to obtain the Lean statements for the actual two executions.
use ebo_runtime::program::parallel::{Plan, Policy, Run};
use serde_json::json;
use sha2::{Digest, Sha256};

const DIAMOND: &str = include_str!("../../../integration/parallel/diamond.ebo");

fn witness(run: &Run<'_>, workers: usize) -> String {
    // Run.trace is in logical plan order, not physical completion order.
    assert_eq!(run.plan.len(), run.trace.len());
    let mut steps = Vec::new();
    for (task, event) in run.plan.iter().zip(&run.trace) {
        assert_eq!(task.name, event.name);
        assert_eq!(event.backend, "cpu");
        assert!(event.worker < workers);
        assert!(event.start_ns <= event.end_ns);
        for dep in &task.reads {
            let input = run.trace.iter().find(|e| e.name == *dep).unwrap();
            assert!(input.end_ns <= event.start_ns);
        }
        steps.push((event.end_ns, (&task.name, &task.reads)));
    }
    // Stable ties preserve the topological order of the original plan.
    steps.sort_by_key(|(end_ns, _)| *end_ns);
    let schedule: Vec<_> = steps.into_iter().map(|(_, step)| step).collect();
    format!("{schedule:?}")
}

#[test]
fn diamond_matches_the_reference_and_exports_its_schedule() {
    // Changing a task body without changing its reads or final answer still
    // requires a review of the hand-written model in Ebo.Reactive.
    assert_eq!(
        format!("{:x}", Sha256::digest(DIAMOND)),
        "f14573fd5b163f711e7b4a40cd6b80b71afbebe8d3bb9cab7198c125ad8446e6"
    );
    let plan = Plan::compile("integration/parallel/diamond.ebo", DIAMOND, "result").unwrap();
    let tasks = plan.tasks();
    assert_eq!(tasks.len(), 4);
    for (task, (name, reads)) in tasks.iter().zip([
        ("base", &[][..]),
        ("left", &["base"]),
        ("right", &["base"]),
        ("result", &["left", "right"]),
    ]) {
        assert_eq!(task.name, name);
        assert_eq!(task.reads, reads);
    }

    // A single-threaded test harness may prefix the first line with the test name.
    println!("\nimport Ebo.Reactive\nopen Ebo.Reactive");
    for workers in [1, 2] {
        let run = plan.run(workers, Policy::Cpu).unwrap();
        assert!(run.sequential_match);
        assert_eq!(run.value, json!({"left": 44, "right": 1764, "total": 1808}));
        let steps = witness(&run, workers);
        println!("example : check {steps} = true := by decide -- workers={workers}");
    }
}
