use ebo_modules::{Program, Source};
use ebo_runtime::{
    algebra::Plan,
    incremental::Watch,
    program::{Engine, Value, offline_call},
    reactive::{Error, Feed, Receipt},
    view::View,
};
use std::{
    future::Future,
    pin::pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

fn m45_program() -> Program {
    Program::link(
        Source::new(
            "m45.ebo",
            include_str!("../../../integration/platform/m45.ebo"),
        ),
        |_, _| panic!("unexpected import"),
    )
    .unwrap()
}

#[test]
fn m45_exported_checks_still_hold() {
    let program = m45_program();
    for name in [
        "test_first",
        "test_keep",
        "test_proof",
        "test_lost",
        "test_fresh",
    ] {
        assert!(
            matches!(
                offline_call(&program, name, vec![]).unwrap(),
                Value::Bool(true)
            ),
            "{name}"
        );
    }
}

fn m45() -> (Plan, [Rc<View>; 3]) {
    let program = m45_program();
    let mut deny = |_: &str, _: &str| panic!("unexpected effect");
    let mut engine = Engine::new(&program, &mut deny);
    let Value::Pattern(plan) = engine.select("query").unwrap() else {
        panic!()
    };
    let views = ["start", "one", "two"].map(|name| {
        let Value::Snapshot(snapshot) = engine.select(name).unwrap() else {
            panic!()
        };
        snapshot
    });
    (*plan, views)
}

#[derive(Default)]
struct Signal(AtomicUsize);
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
impl Signal {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

#[test]
fn m45_witness_then_removal() {
    let (plan, [start, one, two]) = m45();
    let group = ["?person".to_owned()];
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(plan.clone(), &group, 4096, 0).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    assert_eq!(first.batch().previous, None);
    assert_eq!(first.batch().added.len(), 2);
    assert_eq!(first.batch().inserted_witnesses, 3);
    assert_eq!(sub.settle(&first, 1).unwrap(), Receipt::Accepted(0));

    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    let change = {
        let mut wait = pin!(sub.next());
        assert!(wait.as_mut().poll(&mut cx).is_pending());
        assert_eq!(signal.count(), 0);
        assert_eq!(feed.try_commit(0, one.clone()).unwrap(), 1);
        assert_eq!(signal.count(), 1);
        let Poll::Ready(Ok(Some(change))) = wait.as_mut().poll(&mut cx) else {
            panic!()
        };
        change
    };
    let batch = change.batch();
    assert_eq!((batch.previous, batch.revision), (Some(0), 1));
    assert!(batch.removed.is_empty() && batch.added.is_empty());
    assert_eq!(batch.deleted_witnesses, 1);
    assert_eq!(batch.evidence.len(), 1);
    assert_eq!(batch.evidence[0][0].text(), "urn:tasks:ada");
    let live = sub.watch().unwrap();
    live.verify().unwrap();
    let fresh = Watch::new(one, plan.clone(), &group).unwrap();
    assert_eq!(live.counts(), fresh.counts());
    assert_eq!(live.witness_count(), 2);
    sub.settle(&change, 2).unwrap();

    // Publication before the consumer parks must work too.
    feed.try_commit(1, two.clone()).unwrap();
    let last = sub.try_next().unwrap().unwrap();
    assert_eq!(last.batch().removed.len(), 1);
    assert_eq!(last.batch().removed[0][0].text(), "urn:tasks:ada");
    assert!(last.batch().evidence.is_empty());
    let live = sub.watch().unwrap();
    live.verify().unwrap();
    let fresh = Watch::new(two, plan, &group).unwrap();
    assert_eq!(live.counts(), fresh.counts());
    assert!(live.keys().eq(fresh.keys()));
    assert_eq!(live.witness_count(), 1);
    sub.settle(&last, 3).unwrap();
    assert!(sub.try_next().unwrap().is_none());
    assert_eq!(sub.cursor(), Some(2));
    assert_eq!(*sub.state(), 3);
}

#[test]
fn observation_receipts_wake_a_job_and_preserve_equal_payloads() {
    let program = Program::link(
        Source::new(
            "observations.ebo",
            r#"...std::prelude.
...std::rdf::prelude.
:: = <urn:research:>.
start = snapshot(graph {}, incremental: true).
observations = pattern(?source, ?receipt, ?value) {
    ?receipt observedBy ?source.
    ?receipt result ?value.
}."#,
        ),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut engine = Engine::new(&program, &mut deny);
    let Value::Snapshot(start) = engine.select("start").unwrap() else {
        panic!()
    };
    let Value::Pattern(plan) = engine.select("observations").unwrap() else {
        panic!()
    };
    let mut feed = Feed::new(start).unwrap();
    let mut job = feed.subscribe(*plan, &[], 4096, None).unwrap();
    let initial = job.try_next().unwrap().unwrap();
    assert_eq!(job.settle(&initial, None).unwrap(), Receipt::Accepted(0));

    // Materialize an authorized external observation as an actual graph edit.
    let append = |current: &View, id: &str| {
        let text = format!(
            "<{id}> <urn:research:observedBy> <urn:sensor> ; <urn:research:result> <urn:hit> ."
        );
        let observation = ebo_runtime::view::Data::load("event.ttl", text.as_bytes()).unwrap();
        let data = current.data.add(&current.name, &observation).unwrap();
        Rc::new(current.revise(data.into()).unwrap())
    };
    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    for (base, id) in [(0, "urn:r1"), (1, "urn:r2")] {
        let attempt = {
            let mut wait = pin!(job.next());
            assert!(wait.as_mut().poll(&mut cx).is_pending());
            let next = append(feed.current(), id);
            assert_eq!(feed.try_commit(base, next).unwrap(), base + 1);
            assert_eq!(signal.count(), (base + 1) as usize);
            let Poll::Ready(Ok(Some(attempt))) = wait.as_mut().poll(&mut cx) else {
                panic!("consumer did not receive the observation")
            };
            attempt
        };
        let batch = attempt.batch();
        assert_eq!((batch.previous, batch.revision), (Some(base), base + 1));
        assert_eq!(batch.added.len(), 1);
        let row = &batch.added[0];
        assert_eq!(row[0].text(), "urn:sensor");
        assert_eq!(row[1].text(), id);
        assert_eq!(row[2].text(), "urn:hit");
        let accepted = Some((row[1].text().to_string(), batch.revision));
        let mut tx = Context::from_waker(Waker::noop());
        let mut credit = pin!(feed.ready());
        assert!(credit.as_mut().poll(&mut tx).is_pending());
        assert_eq!(
            job.settle(&attempt, accepted.clone()).unwrap(),
            Receipt::Accepted(base + 1)
        );
        assert!(credit.as_mut().poll(&mut tx).is_ready());
        assert_eq!(
            job.settle(&attempt, accepted).unwrap(),
            Receipt::Duplicate(base + 1)
        );
        assert!(matches!(job.settle(&attempt, None), Err(Error::Conflict)));
    }
    assert_eq!(job.watch().unwrap().keys().len(), 2);
    job.cancellation().cancel();
    assert!(matches!(job.try_next(), Err(Error::Closed)));
}

#[test]
fn credit_returns_only_after_all_readers_settle_or_cancel() {
    let (p, [start, one, _]) = m45();
    let mut feed = Feed::new(start).unwrap();
    let mut fast = feed.subscribe(p.clone(), &[], 4096, ()).unwrap();
    let mut slow = feed.subscribe(p.clone(), &[], 4096, ()).unwrap();
    let a = fast.try_next().unwrap().unwrap();
    let b = slow.try_next().unwrap().unwrap();
    assert!(matches!(fast.settle(&b, ()), Err(Error::StaleAttempt)));
    fast.settle(&a, ()).unwrap();
    assert!(matches!(feed.try_commit(0, one.clone()), Err(Error::Full)));
    assert_eq!(feed.revision(), 0);
    assert!(fast.try_next().unwrap().is_none());
    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    {
        let mut wait = pin!(feed.ready());
        assert!(wait.as_mut().poll(&mut cx).is_pending());
        slow.cancellation().cancel();
        assert_eq!(signal.count(), 1);
        assert!(wait.as_mut().poll(&mut cx).is_ready());
    }
    assert!(matches!(slow.settle(&b, ()), Err(Error::Closed)));
    feed.try_commit(0, one.clone()).unwrap();
    assert!(matches!(
        feed.try_commit(0, one),
        Err(Error::StaleRevision { current: 1 })
    ));
    let mut late = feed.subscribe(p, &[], 4096, ()).unwrap();
    let first = late.try_next().unwrap().unwrap();
    assert_eq!((first.batch().previous, first.batch().revision), (None, 1));
    assert_eq!(first.batch().added.len(), 2);
    assert_eq!(fast.try_next().unwrap().unwrap().batch().previous, Some(0));
}

#[test]
fn retry_pins_input_and_stale_workers_cannot_publish() {
    let (p, [start, one, _]) = m45();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, 0).unwrap();
    let old = sub.try_next().unwrap().unwrap();
    assert!(matches!(sub.try_next(), Err(Error::InFlight)));
    let new = sub.retry().unwrap();
    assert!(std::ptr::eq(old.batch(), new.batch()));
    let old = std::thread::spawn(move || old).join().unwrap();
    assert!(matches!(sub.settle(&old, 9), Err(Error::StaleAttempt)));
    assert_eq!((sub.cursor(), *sub.state()), (None, 0));
    assert_eq!(sub.settle(&new, 1).unwrap(), Receipt::Accepted(0));
    feed.try_commit(0, one).unwrap();
    let next = sub.try_next().unwrap().unwrap();
    assert_eq!(sub.settle(&new, 1).unwrap(), Receipt::Duplicate(0));
    assert!(matches!(sub.settle(&new, 99), Err(Error::Conflict)));
    sub.cancellation().cancel();
    assert!(matches!(sub.settle(&next, 2), Err(Error::Closed)));
    assert_eq!((sub.cursor(), *sub.state()), (Some(0), 1));
}

#[test]
fn over_budget_reader_aborts_entire_publication() {
    let (p, [_, _, two]) = m45();
    let mut feed = Feed::new(two.clone()).unwrap();
    assert!(matches!(
        feed.subscribe(p.clone(), &[], 0, ()),
        Err(Error::TooLarge)
    ));
    let mut a = feed.subscribe(p.clone(), &[], 4096, ()).unwrap();
    let first = a.try_next().unwrap().unwrap();
    a.settle(&first, ()).unwrap();
    let mut b = feed.subscribe(p, &[], first.batch().bytes, ()).unwrap();
    let first = b.try_next().unwrap().unwrap();
    b.settle(&first, ()).unwrap();
    // Replace one old key with two entirely different keys.
    let data = ebo_runtime::view::Data::load(
        "sample.ebo",
        b":: = <urn:tasks:>. t3 { owner cat; tag review }. t4 { owner ted; tag todo }.",
    )
    .unwrap();
    let next = Rc::new(two.revise(data.into()).unwrap());
    assert!(matches!(
        feed.try_commit(0, next.clone()),
        Err(Error::TooLarge)
    ));
    assert!(Rc::ptr_eq(feed.current(), &two));
    assert_eq!(
        (feed.revision(), a.cursor(), b.cursor()),
        (0, Some(0), Some(0))
    );
    assert!(a.try_next().unwrap().is_none());
    assert!(b.try_next().unwrap().is_none());
    drop(b);
    feed.try_commit(0, next).unwrap();
    let published = a.try_next().unwrap().unwrap();
    assert_eq!(
        (
            published.batch().added.len(),
            published.batch().removed.len()
        ),
        (2, 1)
    );
}

#[test]
fn silent_revision_and_parked_cancellation_release_watch() {
    let (p, [start, _, _]) = m45();
    let mut feed = Feed::new(start.clone()).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    sub.settle(&first, ()).unwrap();
    feed.try_commit(0, start).unwrap();
    assert_eq!(sub.cursor(), Some(1));
    assert!(sub.try_next().unwrap().is_none());
    let watch = Rc::downgrade(&sub.watch().unwrap());
    let control = sub.cancellation();
    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    let mut wait = pin!(sub.next());
    assert!(wait.as_mut().poll(&mut cx).is_pending());
    control.cancel();
    control.cancel();
    assert_eq!(signal.count(), 1);
    assert!(matches!(
        wait.as_mut().poll(&mut cx),
        Poll::Ready(Err(Error::Closed))
    ));
    assert!(watch.upgrade().is_none());
}

#[test]
fn eof_drains_pending_batch_and_releases_original_view() {
    let (p, [start, one, _]) = m45();
    let original = Rc::downgrade(&start);
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    sub.settle(&first, ()).unwrap();
    feed.try_commit(0, one).unwrap();
    assert!(original.upgrade().is_none());
    drop(feed);
    assert!(!sub.is_drained());
    let pending = sub.try_next().unwrap().unwrap();
    sub.settle(&pending, ()).unwrap();
    assert!(sub.is_drained());
    let mut wait = pin!(sub.next());
    assert!(matches!(
        wait.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(None))
    ));
}

#[test]
fn a_completeness_only_change_is_delivered_and_invalid_input_is_atomic() {
    use ebo_runtime::reason::Regime;
    let (p, [start, _, _]) = m45();
    let mut feed = Feed::new(start.clone()).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    sub.settle(&first, ()).unwrap();
    let untracked = View::new(
        start.data.clone(),
        Regime::None,
        start.name.clone(),
        Default::default(),
    )
    .unwrap();
    assert!(matches!(
        feed.try_commit(0, untracked.into()),
        Err(Error::Watch(_))
    ));
    assert_eq!(feed.revision(), 0);
    assert!(sub.try_next().unwrap().is_none());
    let closed = View::tracked(
        start.data.clone(),
        start.profile,
        start.name.clone(),
        [Arc::new(oxrdf::NamedNode::new("urn:tasks:tag").unwrap())].into(),
    )
    .unwrap();
    feed.try_commit(0, closed.into()).unwrap();
    let change = sub.try_next().unwrap().unwrap();
    let b = change.batch();
    assert!(b.completeness_changed);
    assert!(b.added.is_empty() && b.removed.is_empty() && b.evidence.is_empty());
}

#[test]
fn dropping_a_wait_releases_its_task_without_consuming_credit_or_data() {
    let (p, [start, one, _]) = m45();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    let signal = Arc::new(Signal::default());
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    let owners = Arc::strong_count(&signal);
    {
        let mut wait = pin!(feed.ready());
        assert!(wait.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(Arc::strong_count(&signal), owners);
    let initial = sub.try_next().unwrap().unwrap();
    sub.settle(&initial, ()).unwrap();
    {
        let mut wait = pin!(sub.next());
        assert!(wait.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(Arc::strong_count(&signal), owners);
    feed.try_commit(0, one).unwrap();
    assert_eq!(signal.count(), 0);
    assert_eq!(sub.try_next().unwrap().unwrap().batch().revision, 1);
}

#[test]
fn empty_initial_batch_and_silent_edits_wake_only_the_current_waiter() {
    let (p, [start, _, _]) = m45();
    let empty = ebo_runtime::view::Data::load("empty.ttl", b"").unwrap();
    let empty = Rc::new(start.revise(empty.into()).unwrap());
    let mut feed = Feed::new(empty.clone()).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    assert!(first.batch().added.is_empty());
    assert_eq!(first.batch().previous, None);
    sub.settle(&first, ()).unwrap();
    let old = Arc::new(Signal::default());
    let current = Arc::new(Signal::default());
    let old_waker = Waker::from(old.clone());
    let current_waker = Waker::from(current.clone());
    let mut wait = pin!(sub.next());
    assert!(
        wait.as_mut()
            .poll(&mut Context::from_waker(&old_waker))
            .is_pending()
    );
    let mut cx = Context::from_waker(&current_waker);
    assert!(wait.as_mut().poll(&mut cx).is_pending());
    feed.try_commit(0, empty).unwrap();
    assert_eq!((old.count(), current.count()), (0, 0));
    feed.try_commit(1, start).unwrap();
    assert_eq!((old.count(), current.count()), (0, 1));
    let Poll::Ready(Ok(Some(change))) = wait.as_mut().poll(&mut cx) else {
        panic!()
    };
    let b = change.batch();
    assert_eq!((b.previous, b.revision, b.added.len()), (Some(1), 2, 2));
}

#[test]
fn a_feed_preserves_its_view_contract_without_readers() {
    let (p, [start, one, _]) = m45();
    let untracked = Rc::new(
        View::new(
            start.data.clone(),
            start.profile,
            start.name.clone(),
            Default::default(),
        )
        .unwrap(),
    );
    let mut feed = Feed::new(start.clone()).unwrap();
    assert!(matches!(Feed::new(untracked.clone()), Err(Error::Watch(_))));
    assert!(matches!(
        feed.try_commit(0, untracked),
        Err(Error::Watch(_))
    ));
    let sub = feed.subscribe(p, &[], 4096, ()).unwrap();
    sub.cancellation().cancel();
    let data = ebo_runtime::view::Data::load(
        "other.trig",
        b"<urn:other> { <urn:t> <urn:tag> <urn:review> . }",
    )
    .unwrap();
    let other = View::tracked(
        data.into(),
        start.profile,
        oxrdf::NamedNode::new("urn:other").unwrap().into(),
        Default::default(),
    )
    .unwrap();
    assert!(matches!(
        feed.try_commit(0, other.into()),
        Err(Error::Watch(_))
    ));
    assert!(Rc::ptr_eq(feed.current(), &start));
    assert_eq!(feed.try_commit(0, one).unwrap(), 1);
}

#[test]
fn a_parallel_handler_can_only_settle_the_active_attempt() {
    use ebo_runtime::program::parallel::{Plan as Tasks, Policy};
    let (p, [start, one, _]) = m45();
    let mut feed = Feed::new(start).unwrap();
    let mut sub = feed.subscribe(p, &[], 4096, None).unwrap();
    let first = sub.try_next().unwrap().unwrap();
    // Initial rows set up the view without triggering work.
    sub.settle(&first, None).unwrap();
    feed.try_commit(0, one).unwrap();
    let original = sub.try_next().unwrap().unwrap();
    assert_eq!(original.batch().evidence.len(), 1);
    let plan = Tasks::compile(
        "diamond.ebo",
        include_str!("../../../integration/parallel/diamond.ebo"),
        "result",
    )
    .unwrap();
    let serial = plan.run(1, Policy::Cpu).unwrap();
    let retry = sub.retry().unwrap();
    let parallel = plan.run(2, Policy::Cpu).unwrap();
    assert_eq!(serial.value, parallel.value);
    assert!(matches!(
        sub.settle(&original, Some(serial.value)),
        Err(Error::StaleAttempt)
    ));
    assert_eq!(*sub.state(), None);
    sub.settle(&retry, Some(parallel.value)).unwrap();
    assert_eq!(sub.state().as_ref().unwrap()["total"], 1808);
    assert_eq!(sub.cursor(), Some(1));
}
