//! Run once per mode and sample. Linking and output validation are untimed.
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, encode};
use std::{fmt::Write, hint::black_box, time::Instant};

fn main() {
    let mode = std::env::args().nth(1).unwrap();
    for (size, repeats) in [(1, 20000), (1024, 25)] {
        let mut source = String::new();
        for index in 0..size {
            writeln!(source, "value{index} = {index} + 42.").unwrap();
        }
        let program = Program::link(Source::new("cost.ebo", &source), |_, _| panic!()).unwrap();
        let run = || {
            let mut deny = |_: &str, _: &str| Err("unexpected read".into());
            let mut engine = Engine::new(black_box(&program), &mut deny);
            match mode.as_str() {
                "off" => engine.run_checked(None),
                "on" => engine.run_observed(None, true, &ebo_runtime::program::execution::Execution::new()),
                _ => panic!("expected off or on"),
            }.unwrap()
        };
        let report = run();
        assert_eq!(report.values.len(), size);
        for (name, value) in report.values {
            let index: i64 = name.strip_prefix("value").unwrap().parse().unwrap();
            assert_eq!(encode(value).unwrap(), index + 42);
        }
        for _ in 0..5 {
            black_box(run());
        }
        let start = Instant::now();
        for _ in 0..repeats {
            black_box(run());
        }
        println!("{size},{repeats},{}", start.elapsed().as_nanos());
    }
}
