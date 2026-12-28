use ebo_modules::{Problem, Program, Source};
use ebo_runtime::program::{Engine, Value};

pub fn evaluate(source: &str) -> Result<Value, Problem> {
    fn deny(_: &str, path: &str) -> Result<Source, String> {
        panic!("unexpected host read {path}")
    }
    let program = Program::link(Source::new("records.ebo", source.to_owned()), deny).unwrap();
    Engine::new(&program, &mut deny).select("result")
}

pub fn rejects(source: &str, reason: &str) {
    let error = evaluate(source).err().expect("expected evaluation failure");
    assert!(error.message.contains(reason), "{error}");
}
