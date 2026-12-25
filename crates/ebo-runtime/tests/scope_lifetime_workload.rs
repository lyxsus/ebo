use ebo_modules::{Program, Source};
use ebo_runtime::program::{
    Caller, Value, offline_calls,
    parallel::{Plan, Policy},
};
use serde_json::json;
use std::io::{self, Write};

const WORKLOAD: &str = r#"
    ...std::prelude.
    ...std::nn::prelude.
    ...std::rdf::prelude.
    transient(seed) = {
        numbers = [seed + index for index in arange(256)].
        temporaryTensor = tensor("Int64", numbers).
        sum(toList(temporaryTensor))
    }.
    localSize(seed) = {
        ...std::rdf::prelude.
        localResource = { :: = <urn:local:>. item: Kind. }.
        observed = count(dataset(localResource)).
        observed + seed
    }.
    pub failTensor(seed) = {
        temporary = transient(seed).
        require(temporary < 0, temporary, message: "expected deliberate failure")
    }.
    pub goodTensor(seed) = transient(seed) + 1.
    pub failData(seed) = {
        temporary = localSize(seed).
        require(temporary < 0, temporary, message: "expected deliberate failure")
    }.
    pub goodData(seed) = localSize(seed).
    pub makeClosure(seed) = { base = seed * 2. f(extra) = base + extra. f }.
    pub makeModule(seed) = {
        localResource = { :: = <urn:local:>. item: Kind. pub sample(extra) = seed + extra. }.
        localResource
    }.
    pub useClosure(f, extra) = f(extra).
    pub useModule(holder, extra) = holder::sample(extra) + count(dataset(holder)).
    pub copyGraph(holder) = dataset(holder).
    pub useGraph(data) = count(data).
"#;

fn integer(value: Value) -> i64 {
    match value {
        Value::Integer(number) => number,
        other => panic!("expected integer, got {}", other.kind()),
    }
}
fn invoke(call: &mut Caller<'_>, name: &str, seed: i64, expected: i64) {
    assert_eq!(
        integer(call(name, vec![Value::Integer(seed)]).unwrap()),
        expected
    );
}
fn fail(call: &mut Caller<'_>, name: &str, seed: i64) {
    let error = call(name, vec![Value::Integer(seed)])
        .err()
        .expect("deliberate failure");
    assert!(error.message.contains("expected deliberate failure"));
}
fn mark(round: usize, successful: usize, errors: usize) {
    println!(
        "LIFETIME_WORKLOAD {}",
        json!({"round":round,"successful":successful,"errors":errors})
    );
    io::stdout().flush().unwrap();
}

/// This public API uses one prepared Engine for every call in this closure.
/// A failed request is deliberately handled, then the same engine is reused.
#[test]
fn resident_scope_workload() {
    let program = Program::link(
        Source::new("resident-scope-workload.ebo", WORKLOAD),
        |_, _| Err("no reads".into()),
    )
    .unwrap();
    offline_calls(&program, |call| {
        let closure = call("makeClosure", vec![Value::Integer(7)]).unwrap();
        let holder = call("makeModule", vec![Value::Integer(11)]).unwrap();
        let graph = call("copyGraph", vec![holder.clone()]).unwrap();
        let mut successful = 3;
        let mut errors = 0;
        for round in 0..=1024i64 {
            if round > 0 {
                fail(call, "failTensor", round);
                errors += 1;
                invoke(call, "goodTensor", round, 256 * round + 32641);
                successful += 1;
                fail(call, "failData", round);
                errors += 1;
                invoke(call, "goodData", round, round + 1);
                successful += 1;
            }
            if matches!(round, 0 | 128 | 256 | 512 | 1024) {
                assert_eq!(
                    integer(
                        call("useClosure", vec![closure.clone(), Value::Integer(round)]).unwrap()
                    ),
                    14 + round
                );
                assert_eq!(
                    integer(
                        call("useModule", vec![holder.clone(), Value::Integer(round)]).unwrap()
                    ),
                    12 + round
                );
                assert_eq!(integer(call("useGraph", vec![graph.clone()]).unwrap()), 1);
                successful += 3;
                mark(round as usize, successful, errors);
            }
        }
        assert_eq!(successful, 2066);
        assert_eq!(errors, 2048);
    })
    .unwrap();
}

/// Separate exact parallel control: not an assertion that workers share
/// the resident engine. The public planner independently verifies the DAG.
#[test]
fn parallel_scoped_control() {
    let source = "...std::prelude. base = 6 * 7. left = base + 2. right = base * base. pub result = (left: left, right: right, total: left + right).";
    let plan = Plan::compile("scope-control-diamond.ebo", source, "result").unwrap();
    for workers in [1, 3] {
        let run = plan.run(workers, Policy::Cpu).unwrap();
        assert!(run.sequential_match);
        assert_eq!(run.value, json!({"left":44,"right":1764,"total":1808}));
        assert_eq!(run.trace.len(), 4);
        assert!(
            run.trace
                .iter()
                .all(|event| event.backend == "cpu" && event.worker < workers)
        );
        println!(
            "PARALLEL_CONTROL {}",
            json!({"workers":workers,"tasks":run.trace.len(),"matched":true,"result":run.value})
        );
    }
}
