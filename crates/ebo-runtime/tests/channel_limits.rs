//! Bounded delivery and cancellation behavior of the owner-controlled feed.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    algebra::Plan,
    program::{Engine, Value},
    reactive::{Error, Feed},
    view::{Data, View},
};
use std::{
    future::Future,
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

fn fixture() -> (Plan, [Rc<View>; 2]) {
    let program = Program::link(
        Source::new(
            "channel-limits.ebo",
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
fn batch_byte_limit_is_checked_before_publication() {
    let (plan, [start, next]) = fixture();
    let mut feed = Feed::new(start.clone()).unwrap();
    assert!(matches!(
        feed.subscribe(plan.clone(), &[], 0, ()),
        Err(Error::TooLarge)
    ));
    let mut probe = feed.subscribe(plan.clone(), &[], 4096, ()).unwrap();
    let initial = probe.try_next().unwrap().unwrap();
    let exact_initial_size = initial.batch().bytes;
    probe.settle(&initial, ()).unwrap();

    let mut constrained = feed.subscribe(plan, &[], exact_initial_size, ()).unwrap();
    let initial = constrained.try_next().unwrap().unwrap();
    constrained.settle(&initial, ()).unwrap();
    let next_data = Data::load(
        "next.ebo",
        b":: = <urn:tasks:>. t3 { owner cat; tag review }. t4 { owner ted; tag todo }.",
    )
    .unwrap();
    let changed = Rc::new(next.revise(next_data.into()).unwrap());

    assert!(matches!(feed.try_commit(0, changed), Err(Error::TooLarge)));
    assert_eq!(feed.revision(), 0);
    assert!(Rc::ptr_eq(feed.current(), &start));
    assert!(constrained.try_next().unwrap().is_none());
}

#[test]
fn one_unsettled_batch_bounds_the_feed_and_cancel_returns_credit() {
    let (plan, [start, next]) = fixture();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(plan, &[], 4096, ()).unwrap();
    let initial = sub.try_next().unwrap().unwrap();
    assert!(matches!(feed.try_commit(0, next.clone()), Err(Error::Full)));
    sub.settle(&initial, ()).unwrap();
    feed.try_commit(0, next).unwrap();
    let unchanged = feed.current().clone();
    assert!(matches!(feed.try_commit(1, unchanged), Err(Error::Full)));

    let mut producer_wait = pin!(feed.ready());
    let mut cx = Context::from_waker(Waker::noop());
    assert!(producer_wait.as_mut().poll(&mut cx).is_pending());
    sub.cancellation().cancel();
    assert!(producer_wait.as_mut().poll(&mut cx).is_ready());
    assert!(matches!(sub.try_next(), Err(Error::Closed)));
}

#[test]
fn cancellation_closes_a_parked_consumer() {
    let (plan, [start, _]) = fixture();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(plan, &[], 4096, ()).unwrap();
    let initial = sub.try_next().unwrap().unwrap();
    sub.settle(&initial, ()).unwrap();

    let cancel = sub.cancellation();
    let mut consumer_wait = pin!(sub.next());
    let mut cx = Context::from_waker(Waker::noop());
    assert!(consumer_wait.as_mut().poll(&mut cx).is_pending());
    cancel.cancel();
    assert!(matches!(
        consumer_wait.as_mut().poll(&mut cx),
        Poll::Ready(Err(Error::Closed))
    ));
}
