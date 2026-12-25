use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected host read {path}")
}

#[test]
fn ordered_guards_and_values_are_lazy() {
    let source = r#"
        first = when { true: 10; (1 / 0 == 0): load("forbidden.ttl"); otherwise: 1 / 0; }.
        second = when { false: load("forbidden.ttl"); true: 20; otherwise: 1 / 0; }.
        last = when { false: 1 / 0; false: load("forbidden.ttl"); otherwise: 30; }.
        nested = 1 + when { false: 0; otherwise: when { true: 40; otherwise: 1 / 0 }; }.
        control = if(false, 0, if(true, 20, 1 / 0)).
        symbolic = reduce(when { ?p: 1 / 0; otherwise: 50; }, p:false).
    "#;
    let program = Program::link(Source::new("when.ebo", source.to_owned()), deny).unwrap();
    let report = Engine::new(&program, &mut deny).run(None).unwrap();
    for (name, expected) in [
        ("first", 10), ("second", 20), ("last", 30), ("nested", 41), ("control", 20), ("symbolic", 50),
    ] {
        let actual = &report.values.iter().find(|(key, _)| key == name).unwrap().1;
        assert!(matches!(actual, Value::Integer(value) if *value == expected), "{name}");
    }
}

#[test]
fn reached_errors_use_existing_if_semantics() {
    for (source, expected) in [
        ("value = when { true: 1 / 0; otherwise: 2; }.", "K002"),
        ("value = when { 1: 2; otherwise: 3; }.", "K001"),
        ("value = when { false: 1; (1 / 0 == 0): 2; otherwise: 3; }.", "K002"),
    ] {
        let program = Program::link(Source::new("when-invalid.ebo", source.to_owned()), deny).unwrap();
        let error = Engine::new(&program, &mut deny).run(None).err().expect("expected selected failure");
        assert_eq!(error.code, expected, "{source}");
    }
}
