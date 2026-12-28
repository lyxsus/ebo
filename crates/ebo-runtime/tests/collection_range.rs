use ebo_binary::Scalar;
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

const FIXTURE: &str = include_str!("../../../integration/collection-range/main.ebo");

fn check_ranges(source: &str) {
    let program = Program::link(Source::new("collection-range.ebo", source), |_, path| {
        Err(format!("unexpected import {path}"))
    })
    .expect("link collection range fixture");
    let mut deny = |_: &str, _: &str| Err("unexpected read".into());
    let report = Engine::new(&program, &mut deny)
        .run_checked(None)
        .expect("execute collection range fixture");
    let named = |name: &str| &report.values.iter().find(|(key, _)| key == name).unwrap().1;
    for (name, expected) in [
        ("nnRange", &[0, 1, 2, 3][..]),
        ("collectionRange", &[0, 1, 2, 3][..]),
        ("openedRange", &[1, 4, 7][..]),
    ] {
        let Value::List(items) = named(name) else {
            panic!("{name} should be a list")
        };
        assert_eq!(items.len(), expected.len());
        for (item, target) in items.as_slice().iter().zip(expected) {
            assert!(matches!(item, Value::Integer(n) if n == target), "{name}");
        }
    }
    let Value::Dense(column) = named("columnRange") else {
        panic!("series should return a dense tensor")
    };
    assert_eq!(column.dtype().to_string(), "Int64");
    assert_eq!(column.shape(), &[4]);
    for i in 0..4 {
        assert_eq!(column.get(i).unwrap(), Scalar::Int(i as i128));
    }
}

#[test]
fn both_open_orders_preserve_list_ranges_and_integer_columns() {
    check_ranges(FIXTURE);
    let reversed = FIXTURE.replace(
        "...std::nn.\n...std::collections.",
        "...std::collections.\n...std::nn.",
    );
    assert_ne!(reversed, FIXTURE);
    check_ranges(&reversed);
}
