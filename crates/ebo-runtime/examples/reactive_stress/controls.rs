//! Deterministic controls, separate from the timed workload. Park real
//! futures and count notifications instead of inferring liveness from time.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{Engine, Value},
    reactive::{Error, Feed, Receipt},
    view::Data,
};
use serde::Serialize;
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

#[derive(Default)]
struct Signal(AtomicUsize);

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Signal {
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::SeqCst)
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    rounds: usize,
    queue_peak: u64,
    peak_batch_bytes: usize,
    full_rejections: usize,
    oversize_rejections: usize,
    independent_feed_commits: usize,
    silent_edits: usize,
    idle_wakeups: usize,
    reader_wakeups: usize,
    producer_wakeups: usize,
    stale_workers_rejected: usize,
    retries_accepted: usize,
    duplicate_receipts: usize,
    conflicts_rejected: usize,
    cancelled_before_settlement: usize,
    cancelled_after_settlement: usize,
}

pub fn exercise() -> serde_json::Value {
    const ROUNDS: usize = 64;
    let program = Program::link(
        Source::new(
            "m45.ebo",
            include_str!("../../../../integration/platform/m45.ebo"),
        ),
        |_, _| panic!("unexpected import"),
    )
    .unwrap();
    let mut deny = |_: &str, _: &str| panic!("unexpected effect");
    let mut engine = Engine::new(&program, &mut deny);
    let Value::Pattern(plan) = engine.select("query").unwrap() else {
        panic!("M45 query must be a pattern")
    };
    let [start, one, two] = ["start", "one", "two"].map(|name| {
        let Value::Snapshot(view) = engine.select(name).unwrap() else {
            panic!("M45 {name} must be a snapshot")
        };
        view
    });
    let data = Data::load(
        "large.ebo",
        b":: = <urn:tasks:>. t3 { owner cat; tag review }. t4 { owner ted; tag todo }.",
    )
    .unwrap();
    let large = Rc::new(two.revise(data.into()).unwrap());
    let reader = Arc::new(Signal::default());
    let writer = Arc::new(Signal::default());
    let reader_waker = Waker::from(reader.clone());
    let writer_waker = Waker::from(writer.clone());
    let mut rx = Context::from_waker(&reader_waker);
    let mut tx = Context::from_waker(&writer_waker);
    let mut counts = Counts::default();

    for _ in 0..ROUNDS {
        let mut feed = Feed::new(start.clone()).unwrap();
        let mut sub = feed.subscribe((*plan).clone(), &[], 4096, 0).unwrap();
        let initial = sub.try_next().unwrap().unwrap();
        counts.peak_batch_bytes = counts.peak_batch_bytes.max(initial.batch().bytes);
        sub.settle(&initial, 0).unwrap();
        let original = {
            let mut wait = pin!(sub.next());
            assert!(wait.as_mut().poll(&mut rx).is_pending());
            counts.idle_wakeups += reader.take();
            assert_eq!(feed.try_commit(0, start.clone()).unwrap(), 1);
            counts.silent_edits += 1;
            counts.idle_wakeups += reader.take();
            assert_eq!(counts.idle_wakeups, 0);
            assert_eq!(feed.try_commit(1, one.clone()).unwrap(), 2);
            assert_eq!(reader.take(), 1);
            counts.reader_wakeups += 1;
            let Poll::Ready(Ok(Some(a))) = wait.as_mut().poll(&mut rx) else {
                panic!("missing evidence delta")
            };
            a
        };
        assert_eq!(original.batch().evidence.len(), 1);
        counts.peak_batch_bytes = counts.peak_batch_bytes.max(original.batch().bytes);
        assert_eq!(sub.cursor(), Some(1));
        // Revision distance measures the outstanding batch here because the
        // silent edit already advanced the cursor and the slot is now full.
        counts.queue_peak = counts
            .queue_peak
            .max(feed.revision() - sub.cursor().unwrap());
        assert!(matches!(feed.try_commit(2, two.clone()), Err(Error::Full)));
        counts.full_rejections += 1;
        {
            let mut credit = pin!(feed.ready());
            assert!(credit.as_mut().poll(&mut tx).is_pending());

            // A second feed can publish while this producer waits. One
            // smaller reader must veto the whole publication until cancelled.
            let mut other = Feed::new(two.clone()).unwrap();
            let mut wide = other.subscribe((*plan).clone(), &[], 4096, ()).unwrap();
            let first = wide.try_next().unwrap().unwrap();
            counts.peak_batch_bytes = counts.peak_batch_bytes.max(first.batch().bytes);
            wide.settle(&first, ()).unwrap();
            let mut small = other
                .subscribe((*plan).clone(), &[], first.batch().bytes, ())
                .unwrap();
            let first = small.try_next().unwrap().unwrap();
            small.settle(&first, ()).unwrap();
            assert!(matches!(
                other.try_commit(0, large.clone()),
                Err(Error::TooLarge)
            ));
            counts.oversize_rejections += 1;
            assert!(Rc::ptr_eq(other.current(), &two));
            assert!(wide.try_next().unwrap().is_none());
            small.cancellation().cancel();
            assert_eq!(other.try_commit(0, large.clone()).unwrap(), 1);
            let pending = wide.try_next().unwrap().unwrap();
            assert_eq!(pending.batch().added.len(), 2);
            assert_eq!(pending.batch().removed.len(), 1);
            counts.peak_batch_bytes = counts.peak_batch_bytes.max(pending.batch().bytes);
            counts.independent_feed_commits += 1;
            assert!(matches!(other.try_commit(1, two.clone()), Err(Error::Full)));
            counts.full_rejections += 1;
            {
                let mut blocked = pin!(other.ready());
                assert!(blocked.as_mut().poll(&mut tx).is_pending());
                assert_eq!(writer.take(), 0);
                let cancel = wide.cancellation();
                cancel.cancel();
                cancel.cancel();
                assert_eq!(writer.take(), 1);
                counts.producer_wakeups += 1;
                assert!(blocked.as_mut().poll(&mut tx).is_ready());
            }
            assert!(matches!(wide.settle(&pending, ()), Err(Error::Closed)));
            assert_eq!(wide.cursor(), Some(0));
            assert_eq!(other.try_commit(1, two.clone()).unwrap(), 2);
            counts.independent_feed_commits += 1;
            counts.cancelled_before_settlement += 1;

            let worker = std::thread::spawn(move || {
                let result = original.batch().deleted_witnesses;
                (original, result)
            });
            let retry = sub.retry().unwrap();
            let (stale, result) = worker.join().unwrap();
            assert!(std::ptr::eq(stale.batch(), retry.batch()));
            assert_eq!(result, 1);
            assert!(matches!(
                sub.settle(&stale, result),
                Err(Error::StaleAttempt)
            ));
            counts.stale_workers_rejected += 1;
            assert_eq!((*sub.state(), sub.cursor()), (0, Some(1)));
            assert_eq!(writer.take(), 0);
            assert!(credit.as_mut().poll(&mut tx).is_pending());
            assert_eq!(sub.settle(&retry, result).unwrap(), Receipt::Accepted(2));
            counts.retries_accepted += 1;
            assert_eq!(writer.take(), 1);
            counts.producer_wakeups += 1;
            assert!(credit.as_mut().poll(&mut tx).is_ready());
            assert_eq!(sub.settle(&retry, result).unwrap(), Receipt::Duplicate(2));
            counts.duplicate_receipts += 1;
            assert!(matches!(
                sub.settle(&retry, result + 1),
                Err(Error::Conflict)
            ));
            counts.conflicts_rejected += 1;
        }
        sub.cancellation().cancel();
        assert!(sub.watch().is_none());
        assert_eq!(feed.try_commit(2, two.clone()).unwrap(), 3);
        assert_eq!((*sub.state(), sub.cursor()), (1, Some(2)));
        assert_eq!((writer.take(), reader.take()), (0, 0));
        counts.cancelled_after_settlement += 1;
        counts.rounds += 1;
    }
    assert_eq!(counts.rounds, ROUNDS);
    assert_eq!(counts.queue_peak, 1);
    assert_eq!(counts.full_rejections, 2 * ROUNDS);
    assert_eq!(counts.independent_feed_commits, 2 * ROUNDS);
    assert_eq!(counts.producer_wakeups, 2 * ROUNDS);
    assert_eq!(counts.reader_wakeups, ROUNDS);
    serde_json::to_value(counts).unwrap()
}
