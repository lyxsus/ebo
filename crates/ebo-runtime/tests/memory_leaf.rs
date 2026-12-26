//! Both import paths must reach the allocator and the evaluator in this process.
use ebo_modules::{Program, Source};
use ebo_runtime::{memory, program::Engine};
use std::time::Duration;

#[global_allocator]
static HEAP: memory::Counted = ebo_memory::Counted;

#[test]
fn counted_allocations_reach_the_evaluator() {
    let program = Program::link(Source::new("budget.ebo", "a = 42."), |_, _| panic!()).unwrap();
    let evaluate = || Engine::new(&program, &mut |_, _| panic!()).select("a");
    let allowance = memory::Allowance {
        time: None,
        bytes: Some(1 << 20),
    };
    let (error, reason) = ebo_memory::within(allowance, || {
        let held = std::hint::black_box(vec![0u8; 2 << 20]);
        let error = evaluate()
            .err()
            .expect("allocation must exhaust the allowance");
        drop(held);
        error
    });
    assert_eq!(error.code, "M009");
    assert_eq!(reason.as_deref(), Some(error.message.as_str()));
    assert!(evaluate().is_ok());
}

#[test]
fn limits_are_shared_across_imports_and_deadlines_stay_on_the_calling_thread() {
    memory::configure(Some("256M")).unwrap();
    assert_eq!(ebo_memory::limit(), 256 << 20);
    ebo_memory::configure(Some("none")).unwrap();
    assert_eq!(memory::inherited(), "none");

    let expired = ebo_memory::Allowance {
        time: Some(Duration::ZERO),
        bytes: None,
    };
    let (error, reason) = memory::within(expired, || {
        assert_eq!(
            std::thread::spawn(ebo_memory::exceeded).join().unwrap(),
            None
        );
        ebo_memory::exceeded()
    });
    assert_eq!(reason.as_deref(), Some("time limit of 0 s reached"));
    assert_eq!(error, reason);
    assert_eq!(ebo_memory::exceeded(), None);
}
