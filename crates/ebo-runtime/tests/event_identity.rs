//! Focused regression coverage for event and attempt identity.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    algebra::Plan,
    program::{Engine, Value},
    reactive::{Error, Feed, Receipt},
    view::View,
};
use std::rc::Rc;

fn fixture() -> (Plan, [Rc<View>; 2]) {
    let program = Program::link(
        Source::new(
            "event-identity.ebo",
            include_str!("../../../integration/platform/m45.ebo"),
        ),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected effect");
    let mut engine = Engine::new(&program, &mut deny);
    let Value::Pattern(plan) = engine.select("query").unwrap() else {
        panic!()
    };
    let views = ["start", "one"].map(|name| {
        let Value::Snapshot(view) = engine.select(name).unwrap() else {
            panic!()
        };
        view
    });
    (*plan, views)
}

#[test]
fn retry_keeps_event_identity_but_fences_the_old_attempt() {
    let (plan, [start, _]) = fixture();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(plan, &[], 4096, 0_u8).unwrap();

    let old = sub.try_next().unwrap().unwrap();
    let old_batch = old.batch();
    let retry = sub.retry().unwrap();
    assert!(std::ptr::eq(old_batch, retry.batch()));
    assert!(matches!(sub.settle(&old, 1), Err(Error::StaleAttempt)));
    assert_eq!(sub.cursor(), None);
    assert_eq!(sub.settle(&retry, 1).unwrap(), Receipt::Accepted(0));
    assert_eq!(sub.settle(&retry, 1).unwrap(), Receipt::Duplicate(0));
    assert!(matches!(sub.settle(&retry, 2), Err(Error::Conflict)));
    assert_eq!(sub.cursor(), Some(0));
}

#[test]
fn attempt_identity_does_not_cross_subscriptions() {
    let (plan, [start, _]) = fixture();
    let mut first_feed = Feed::new(start.clone()).unwrap();
    let mut second_feed = Feed::new(start).unwrap();
    let mut first = first_feed.subscribe(plan.clone(), &[], 4096, ()).unwrap();
    let mut second = second_feed.subscribe(plan, &[], 4096, ()).unwrap();
    let a = first.try_next().unwrap().unwrap();
    let b = second.try_next().unwrap().unwrap();

    assert!(matches!(second.settle(&a, ()), Err(Error::StaleAttempt)));
    assert_eq!(second.settle(&b, ()).unwrap(), Receipt::Accepted(0));
    assert_eq!(first.settle(&a, ()).unwrap(), Receipt::Accepted(0));
}
