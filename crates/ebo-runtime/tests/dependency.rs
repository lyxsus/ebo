use ebo_modules::{Program, Source, content_id};
use ebo_runtime::{
    incremental::dependency::{Dependencies, Error, Node, Snapshot},
    program::{Value, offline_call},
};
use std::{cell::Cell, collections::BTreeMap, convert::Infallible};

// The host describes exactly which fields comprise an observation. Ebo values
// here are typed before comparison, including witnesses, not just the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Observation {
    Number(i64),
    Truth(bool),
    Evidence { answer: bool, witnesses: Vec<i64> },
}
use Observation::{Evidence, Number, Truth};

impl Observation {
    fn native(&self) -> Value {
        match self {
            Number(n) => Value::Integer(*n),
            Truth(b) => Value::Bool(*b),
            Evidence { answer, witnesses } => Value::Record(
                [
                    ("answer".into(), Value::Bool(*answer)),
                    (
                        "witnesses".into(),
                        Value::List(witnesses.iter().map(|&id| Value::Integer(id)).collect()),
                    ),
                ]
                .into(),
            ),
        }
    }

    fn observed(value: Value) -> Result<Self, String> {
        match value {
            Value::Integer(n) => Ok(Number(n)),
            Value::Bool(b) => Ok(Truth(b)),
            Value::Record(fields) => {
                let (Some(Value::Bool(answer)), Some(Value::List(witnesses))) =
                    (fields.get("answer"), fields.get("witnesses"))
                else {
                    return Err("invalid evidence record".into());
                };
                let witnesses = witnesses
                    .iter()
                    .map(|value| match value {
                        Value::Integer(id) => Ok(*id),
                        _ => Err("invalid witness position".into()),
                    })
                    .collect::<Result<_, String>>()?;
                Ok(Evidence {
                    answer: *answer,
                    witnesses,
                })
            }
            _ => Err("unexpected observation kind".into()),
        }
    }
}

#[test]
fn actual_ebo_operators_match_independent_full_rebuild() {
    const SOURCE: &str = r#"
        ...std::prelude.
        ...std::collections.
        pub positive(n) = n > 0.
        pub left(p) = if(p, 2, 0).
        pub right(p) = if(p, 3, 0).
        pub diamond(a, b) = a + b.
        pub proof(a, b) = (
            answer: a | b,
            witnesses: concat(if(a, [0], []), if(b, [1], []))
        ).
        pub truth(p) = p::answer.
        pub witnessCount(p) = count(p::witnesses).
        pub scaled(n) = n * 4.
    "#;
    let program = Program::link(Source::new("operators.ebo", SOURCE), |_, _| panic!()).unwrap();
    let graph = Dependencies::new(
        content_id(SOURCE.as_bytes()),
        vec![
            Node::input("n"),
            Node::input("m"),
            Node::input("a"),
            Node::input("b"),
            Node::derived("positive", vec![0]),
            Node::derived("left", vec![4]),
            Node::derived("right", vec![4]),
            Node::derived("diamond", vec![5, 6]),
            Node::derived("proof", vec![2, 3]),
            Node::derived("truth", vec![8]),
            Node::derived("witnessCount", vec![8]),
            Node::derived("scaled", vec![1]),
        ],
        |node, arguments: &[&Observation]| {
            Observation::observed(
                offline_call(
                    &program,
                    node.id(),
                    arguments.iter().map(|v| v.native()).collect(),
                )
                .map_err(|e| e.to_string())?,
            )
        },
    )
    .unwrap();

    // An independent full reference, not an invocation of the scheduler or
    // the Ebo functions under test.
    fn reference(inputs: &[Observation; 4]) -> Vec<Observation> {
        let [Number(n), Number(m), Truth(a), Truth(b)] = inputs else {
            panic!("bad reference input")
        };
        let positive = *n > 0;
        let witnesses: Vec<_> = [*a, *b]
            .into_iter()
            .enumerate()
            .filter_map(|(i, valid)| valid.then_some(i as i64))
            .collect();
        let answer = *a || *b;
        let mut result = inputs.to_vec();
        result.extend([
            Truth(positive),
            Number(if positive { 2 } else { 0 }),
            Number(if positive { 3 } else { 0 }),
            Number(if positive { 5 } else { 0 }),
            Evidence {
                answer,
                witnesses: witnesses.clone(),
            },
            Truth(answer),
            Number(witnesses.len() as i64),
            Number(m * 4),
        ]);
        result
    }
    fn compare(state: &Snapshot<'_, Observation, String>, expected: &[Observation]) {
        assert_eq!(state.nodes().len(), expected.len());
        for (index, value) in expected.iter().enumerate() {
            assert_eq!(state.value(index), Some(value), "node {index}");
        }
    }
    let mut inputs = [Number(1), Number(4), Truth(true), Truth(true)];
    let mut state = graph
        .rebuild(inputs.clone().into_iter().enumerate())
        .unwrap();
    let old = reference(&inputs);
    compare(&state, &old);
    assert_eq!(state.changes().evaluated.len(), 8);
    let mut evaluated = 0;
    for (edits, expected_calls) in [
        (vec![(0, Number(2))], vec![4]),
        (vec![(2, Truth(false))], vec![8, 9, 10]),
        (vec![(3, Truth(false))], vec![8, 9, 10]),
        (vec![(0, Number(-1))], vec![4, 5, 6, 7]),
        (
            vec![(0, Number(5)), (1, Number(6)), (2, Truth(true))],
            (4..=11).collect(),
        ),
        (vec![(0, Number(5))], vec![]),
    ] {
        let before = reference(&inputs);
        let next = state.advance(state.revision(), edits.clone()).unwrap();
        for (i, v) in edits {
            inputs[i] = v;
        }
        let expected = reference(&inputs);
        let changed: Vec<_> = before
            .iter()
            .zip(&expected)
            .enumerate()
            .filter_map(|(i, (a, b))| (a != b).then_some(i))
            .collect();
        compare(&next, &expected);
        compare(&state, &before);
        assert_eq!(next.changes().evaluated, expected_calls);
        assert_eq!(next.changes().changed, changed);
        evaluated += next.changes().evaluated.len();
        state = next;
    }
    assert_eq!(evaluated, 19); // 19 rather than 6 * 8 = 48 after the initial build.
    assert_eq!(state.revision().number(), 6);
    assert_eq!(state.changes().edges_visited, 0);
    assert_eq!(state.version(), graph.version());
}

#[test]
fn sparse_update_shares_untouched_values_and_never_scans_the_full_graph() {
    const GROUPS: usize = 4096;
    let nodes = (0..GROUPS)
        .flat_map(|g| {
            let i = g * 3;
            [
                Node::input(format!("input-{g}")),
                Node::derived(format!("first-{g}"), vec![i, i]),
                Node::derived(format!("second-{g}"), vec![i + 1]),
            ]
        })
        .collect();
    let graph = Dependencies::new("sparse-v1", nodes, |_, values: &[&usize]| {
        Ok::<_, Infallible>(values.iter().copied().sum::<usize>() + 1)
    })
    .unwrap();
    let first = graph.rebuild((0..GROUPS).map(|g| (g * 3, g))).unwrap();
    let chosen = 1953;
    let next = first
        .advance(first.revision(), [(chosen * 3, 9000)])
        .unwrap();
    assert_eq!(next.changes().evaluated, [chosen * 3 + 1, chosen * 3 + 2]);
    assert_eq!(next.changes().edges_visited, 2);
    for g in 0..GROUPS {
        let new = if g == chosen { 9000 } else { g };
        for (offset, expected) in [new, new * 2 + 1, new * 2 + 2].into_iter().enumerate() {
            let index = g * 3 + offset;
            assert_eq!(next.value(index), Some(&expected));
            if g != chosen {
                assert!(std::ptr::eq(
                    first.value(index).unwrap(),
                    next.value(index).unwrap()
                ));
            }
        }
    }
}

#[test]
fn malformed_definitions_are_refused_before_evaluation() {
    let never = |_: &Node, _: &[&i64]| -> Result<i64, Infallible> { panic!() };
    assert!(matches!(
        Dependencies::new("", vec![], never),
        Err(Error::EmptyVersion)
    ));
    assert!(matches!(
        Dependencies::new("v", vec![Node::input("")], never),
        Err(Error::EmptyId { node: 0 })
    ));
    assert!(matches!(
        Dependencies::new("v", vec![Node::input("a"), Node::input("a")], never),
        Err(Error::DuplicateId { .. })
    ));
    assert!(matches!(
        Dependencies::new("v", vec![Node::derived("a", vec![0])], never),
        Err(Error::InvalidDependency { .. })
    ));
    assert!(matches!(
        Dependencies::new(
            "v",
            vec![Node::derived("a", vec![1]), Node::derived("b", vec![0])],
            never
        ),
        Err(Error::InvalidDependency { .. })
    ));
    assert!(matches!(
        Dependencies::new(
            "v",
            vec![Node::Derived {
                id: "effect".into(),
                dependencies: vec![],
                pure: false
            }],
            never
        ),
        Err(Error::Effectful { node: 0 })
    ));
}

#[test]
fn bad_revisions_and_evaluator_failure_are_atomic() {
    let calls = Cell::new(0);
    let graph = Dependencies::new(
        "atomic-v1",
        vec![
            Node::derived("constant", vec![]),
            Node::input("input"),
            Node::derived("sum", vec![0, 1]),
            Node::derived("validate", vec![2]),
        ],
        |node, values: &[&i64]| {
            calls.set(calls.get() + 1);
            let value = values.iter().copied().sum::<i64>();
            if node.id() == "validate" && value < 0 {
                Err("negative value")
            } else {
                Ok(value)
            }
        },
    )
    .unwrap();
    assert!(matches!(
        graph.rebuild([]),
        Err(Error::MissingInput { node: 1 })
    ));
    assert!(matches!(
        graph.rebuild([(1, 1), (3, 2)]),
        Err(Error::DerivedEdit { node: 3 })
    ));
    assert_eq!(calls.get(), 0);
    let base = graph.rebuild([(1, 1)]).unwrap();
    assert_eq!(calls.get(), 3);
    for edits in [
        vec![(1, 2), (1, 3)],
        vec![(1, 2), (2, 3)],
        vec![(1, 2), (20, 3)],
    ] {
        assert!(base.advance(base.revision(), edits).is_err());
    }
    assert_eq!(calls.get(), 3);
    assert!(matches!(
        base.advance(base.revision(), [(1, -1)]),
        Err(Error::Evaluation { node: 3, .. })
    ));
    assert_eq!(base.value(1), Some(&1));
    assert_eq!(base.value(2), Some(&1));
    assert_eq!(base.value(3), Some(&1));
    let a = base.advance(base.revision(), [(1, 2)]).unwrap();
    let b = base.advance(base.revision(), [(1, 3)]).unwrap();
    assert_eq!(a.revision().number(), b.revision().number());
    assert_ne!(a.revision(), b.revision());
    assert!(matches!(
        a.advance(b.revision(), [(1, 4)]),
        Err(Error::StaleRevision { .. })
    ));
    assert!(matches!(
        a.advance(base.revision(), [(1, 4)]),
        Err(Error::StaleRevision { .. })
    ));
    let other = graph.rebuild([(1, 1)]).unwrap();
    assert_ne!(other.revision(), base.revision());
    assert!(matches!(
        base.advance(other.revision(), [(1, 4)]),
        Err(Error::StaleRevision { .. })
    ));
    let next = a.advance(a.revision(), [(1, 4)]).unwrap();
    assert_eq!(next.value(3), Some(&4));
}

#[test]
fn generated_dags_match_a_full_reference_over_batched_edits() {
    fn draw(seed: &mut u64, limit: usize) -> usize {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((*seed >> 32) as usize) % limit
    }
    for seed in 1..=8 {
        let mut rng = seed;
        let mut nodes = vec![];
        let mut inputs = BTreeMap::new();
        let mut predecessors = vec![];
        for i in 0..128 {
            let id = format!("n{i}");
            if i < 8 || draw(&mut rng, 8) == 0 {
                nodes.push(Node::input(id));
                inputs.insert(i, draw(&mut rng, 23));
                predecessors.push(None);
            } else {
                let dependencies = (0..draw(&mut rng, 5))
                    .map(|_| draw(&mut rng, i))
                    .collect::<Vec<_>>();
                predecessors.push(Some(dependencies.clone()));
                nodes.push(Node::derived(id, dependencies));
            }
        }
        let graph = Dependencies::new("generated-v1", nodes, |_, args: &[&usize]| {
            Ok::<_, Infallible>((args.iter().copied().sum::<usize>() + 3) % 23)
        })
        .unwrap();
        let mut state = graph.rebuild(inputs.iter().map(|(&i, &v)| (i, v))).unwrap();
        let keys: Vec<_> = inputs.keys().copied().collect();
        for _ in 0..128 {
            let edits: BTreeMap<_, _> = (0..4)
                .map(|_| (keys[draw(&mut rng, keys.len())], draw(&mut rng, 23)))
                .collect();
            let next = state.advance(state.revision(), edits.clone()).unwrap();
            inputs.extend(edits);
            let mut expected = vec![];
            for (i, deps) in predecessors.iter().enumerate() {
                expected.push(match deps {
                    None => inputs[&i],
                    Some(deps) => (deps.iter().map(|&j| expected[j]).sum::<usize>() + 3) % 23,
                });
                assert_eq!(next.value(i), expected.last());
            }
            let changed: Vec<_> = expected
                .iter()
                .enumerate()
                .filter_map(|(i, v)| (state.value(i) != Some(v)).then_some(i))
                .collect();
            assert_eq!(next.changes().changed, changed);
            assert!(
                next.changes()
                    .evaluated
                    .windows(2)
                    .all(|pair| pair[0] < pair[1])
            );
            state = next;
        }
    }
}

#[test]
fn native_replay_emits_data_deltas_and_refuses_effects() {
    use ebo_runtime::program::Engine;
    const PREFIX: &str = r#"
        ...std::prelude.
        ...std::collections.
        nodes = [
            (id:"a", input:true, pure:true, deps:[], value:true),
            (id:"b", input:true, pure:true, deps:[], value:true),
            (id:"proof", input:false, pure:true, deps:[0,1])
        ].
        evaluate(node, values) = (
            answer: values[0] | values[1],
            witnesses: concat(if(values[0], [0], []), if(values[1], [1], []))
        ).
    "#;
    fn yes(code: &str) -> Value {
        let program = Program::link(
            Source::new("dependency.ebo", format!("{PREFIX}{code}")),
            |_, _| panic!(),
        )
        .unwrap();
        Engine::new(&program, &mut |_, _| panic!())
            .select("result")
            .unwrap()
    }
    assert!(matches!(
        yes(r#"
        run = std::incremental::replay(nodes, "v1", [
            [(index:0,value:false)],
            [(index:0,value:false)],
            [(index:1,value:false)]
        ], evaluate).
        first = run::receipts[1].
        idle = run::receipts[2].
        last = run::receipts[3].
        result = first::evaluated == [2] & first::edgesVisited == 1 & count(first::changes) == 2
            & first::changes[1]::value == (answer:true,witnesses:[1])
            & idle::evaluated == [] & idle::changes == [] & idle::edgesVisited == 0
            & last::changes[1]::value == (answer:false,witnesses:[]).
    "#),
        Value::Bool(true)
    ));
    for (code, expected) in [
        (
            r#"result = std::incremental::replay(nodes,"v1",[[(index:0,value:false),(index:0,value:true)]],evaluate)."#,
            "multiple edits",
        ),
        (
            r#"result = std::incremental::replay(nodes,"v1",[[(index:2,value:0)]],evaluate)."#,
            "cannot edit derived",
        ),
        (
            r#"result = std::incremental::replay([(id:"x",input:false,pure:false,deps:[])],"v1",[],evaluate)."#,
            "not pure",
        ),
        (
            r#"effect(node, values) = std::rdf::load("never-read.ttl"). result = std::incremental::replay(nodes,"v1",[],effect)."#,
            "capability denied",
        ),
        (
            r#"escape(node, values) = evaluate. result = std::incremental::replay(nodes,"v1",[],escape)."#,
            "cannot compare",
        ),
    ] {
        let program = Program::link(
            Source::new("dependency.ebo", format!("{PREFIX}{code}")),
            |_, _| panic!(),
        )
        .unwrap();
        let Err(problem) =
            Engine::new(&program, &mut |_, _| panic!("unexpected read")).select("result")
        else {
            panic!("invalid replay accepted")
        };
        assert!(problem.to_string().contains(expected), "{problem}");
    }
}
