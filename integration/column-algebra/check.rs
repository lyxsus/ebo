use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

pub fn run(code: &str) -> Vec<Vec<i64>> {
    let p = Program::link(Source::new("main.ebo", code), |_, _| unreachable!()).unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected host read");
    let mut engine = Engine::new(&p, &mut deny);
    let value = engine
        .run_checked(Some("result"))
        .unwrap()
        .values
        .pop()
        .unwrap()
        .1;
    let Value::List(rows) = value else {
        panic!("expected a list of vectors")
    };
    rows.as_slice()
        .iter()
        .map(|v| {
            let Value::Dense(t) = v else {
                panic!("expected tensor")
            };
            assert_eq!(t.dtype().to_string(), "Int64");
            assert_eq!(t.shape().len(), 1);
            t.bytes()
                .as_slice()
                .as_chunks::<8>()
                .0
                .iter()
                .copied()
                .map(i64::from_le_bytes)
                .collect()
        })
        .collect()
}

pub fn reject(code: &str, expected: &str) {
    let p = Program::link(Source::new("main.ebo", code), |_, _| unreachable!()).unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected host read");
    let mut engine = Engine::new(&p, &mut deny);
    let error = engine
        .run_checked(Some("result"))
        .err()
        .expect("accepted invalid input");
    assert!(error.to_string().contains(expected), "{error}");
}
