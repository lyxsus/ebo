//! Ordered in-memory subscriptions. The graph and watches stay on the
//! owner's local executor. Only immutable attempts travel to workers.
use crate::{
    algebra::{Key, Plan},
    incremental::{Delta, Watch},
    reason::Fault,
    view::View,
};
use std::{
    cell::RefCell,
    future::poll_fn,
    rc::{Rc, Weak},
    sync::Arc,
    task::{Poll, Waker},
};

#[derive(Debug)]
pub enum Error {
    Watch(Fault),
    StaleRevision { current: u64 },
    Exhausted,
    Full,
    TooLarge,
    Closed,
    InFlight,
    StaleAttempt,
    Conflict,
    Rejected(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Watch(fault) => write!(f, "{fault}"),
            Self::StaleRevision { current } => {
                write!(f, "stale feed revision, current is {current}")
            }
            Self::Exhausted => f.write_str("feed revision counter exhausted"),
            Self::Full => f.write_str("a subscriber still has an unsettled batch"),
            Self::TooLarge => f.write_str("batch exceeds the subscriber's byte limit"),
            Self::Closed => f.write_str("subscription cancelled"),
            Self::InFlight => f.write_str("attempt already in flight"),
            Self::StaleAttempt => f.write_str("attempt is no longer active on this subscription"),
            Self::Conflict => f.write_str("attempt already settled with a different record"),
            Self::Rejected(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Watch(fault) => Some(fault),
            _ => None,
        }
    }
}

/// Initial data has no predecessor. Keys retain native RDF term identity.
#[derive(Debug)]
pub struct Batch {
    pub previous: Option<u64>,
    pub revision: u64,
    pub added: Vec<Key>,
    pub removed: Vec<Key>,
    pub evidence: Vec<Key>,
    pub reason_changed: Vec<Key>,
    pub completeness_changed: bool,
    pub inserted_witnesses: usize,
    pub deleted_witnesses: usize,
    /// Header, key and term storage and full lexical bytes, even for shared strings.
    /// This is a payload budget, not allocator accounting.
    pub bytes: usize,
}
impl Batch {
    fn project(
        w: &Watch,
        previous: Option<u64>,
        revision: u64,
        limit: usize,
    ) -> Result<Option<Arc<Self>>, Error> {
        let c = w.changes();
        let groups = [&c.added, &c.removed, &c.evidence, &c.reason_changed];
        if previous.is_some() && !c.completeness_changed && groups.iter().all(|g| g.is_empty()) {
            return Ok(None);
        }
        // Check the entire projection before allocating its delivery.
        let mut bytes = size_of::<Self>();
        if bytes > limit {
            return Err(Error::TooLarge);
        }
        for key in groups.into_iter().flatten() {
            bytes = bytes
                .saturating_add(size_of::<Key>())
                .saturating_add(size_of_val(key.as_slice()));
            for t in key {
                bytes = bytes.saturating_add(t.text().len())
            }
            if bytes > limit {
                return Err(Error::TooLarge);
            }
        }
        let [added, removed, evidence, reason_changed] =
            groups.map(|g| g.iter().cloned().collect());
        Ok(Some(Arc::new(Self {
            previous,
            revision,
            added,
            removed,
            evidence,
            reason_changed,
            completeness_changed: c.completeness_changed,
            inserted_witnesses: c.inserted_witnesses,
            deleted_witnesses: c.deleted_witnesses,
            bytes,
        })))
    }
}

// The waiting future owns the waker. Dropping that future immediately releases
// its task, even when the feed and subscription live on without another event.
#[derive(Default)]
struct Waiter(Option<Rc<Waker>>);
impl Waiter {
    fn register(&mut self, waker: &Waker) -> Weak<Waker> {
        if let Some(w) = &self.0
            && w.will_wake(waker)
        {
            return Rc::downgrade(w);
        }
        Rc::downgrade(self.0.insert(Rc::new(waker.clone())))
    }
}

struct Slot {
    watch: Option<Rc<Watch>>,
    limit: usize,
    cursor: Option<u64>,
    pending: Option<Arc<Batch>>,
    token: Option<Arc<()>>,
    reader: Weak<Waker>,
    writer: Weak<Waker>,
    eof: bool,
}
type Link = Weak<RefCell<Slot>>;

pub struct Feed {
    current: Rc<View>,
    revision: u64,
    readers: Vec<Link>,
}
impl Feed {
    /// Pin the graph name and reasoning profile, even with no subscribers.
    pub fn new(current: Rc<View>) -> Result<Self, Error> {
        Delta::validate_views(&current, &current).map_err(Error::Watch)?;
        Ok(Self {
            current,
            revision: 0,
            readers: vec![],
        })
    }
    pub fn current(&self) -> &Rc<View> {
        &self.current
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Registration and snapshot acquisition are one exclusive operation.
    pub fn subscribe<S>(
        &mut self,
        plan: Plan,
        by: &[String],
        max_bytes: usize,
        state: S,
    ) -> Result<Subscription<S>, Error> {
        let watch = Watch::new(self.current.clone(), plan, by).map_err(Error::Watch)?;
        self.attach(Rc::new(watch), max_bytes, state)
    }

    pub(crate) fn attach<S>(
        &mut self,
        watch: Rc<Watch>,
        max_bytes: usize,
        state: S,
    ) -> Result<Subscription<S>, Error> {
        if !Rc::ptr_eq(&watch.view, &self.current) {
            return Err(Error::StaleRevision {
                current: self.revision,
            });
        }
        let pending = Batch::project(&watch, None, self.revision, max_bytes)?;
        let slot = Rc::new(RefCell::new(Slot {
            watch: Some(watch),
            limit: max_bytes,
            cursor: None,
            pending,
            token: None,
            reader: Weak::new(),
            writer: Weak::new(),
            eof: false,
        }));
        self.prune();
        self.readers.push(Rc::downgrade(&slot));
        Ok(Subscription {
            slot,
            state,
            last: None,
        })
    }
    fn prune(&mut self) {
        self.readers
            .retain(|r| r.upgrade().is_some_and(|s| s.borrow().watch.is_some()));
    }

    /// Await credit before constructing the next snapshot. No timers.
    pub async fn ready(&mut self) {
        let mut waiter = Waiter::default();
        poll_fn(|cx| {
            self.prune();
            for slot in self.readers.iter().filter_map(Weak::upgrade) {
                if slot.borrow().pending.is_some() {
                    slot.borrow_mut().writer = waiter.register(cx.waker());
                    return Poll::Pending;
                }
            }
            Poll::Ready(())
        })
        .await
    }

    /// Stage all projections before publishing anything or waking any reader.
    pub fn try_commit(&mut self, expected: u64, next: Rc<View>) -> Result<u64, Error> {
        Ok(self.prepare(expected, next)?.publish())
    }

    // The borrow is the producer's only credit. Dropping it aborts without
    // moving the watch cursor or waking any reader.
    pub(crate) fn prepare(
        &mut self,
        expected: u64,
        next: Rc<View>,
    ) -> Result<Publication<'_>, Error> {
        if expected != self.revision {
            return Err(Error::StaleRevision {
                current: self.revision,
            });
        }
        let revision = expected.checked_add(1).ok_or(Error::Exhausted)?;
        self.prune();
        if self
            .readers
            .iter()
            .filter_map(Weak::upgrade)
            .any(|r| r.borrow().pending.is_some())
        {
            return Err(Error::Full);
        }
        // A feed without a live reader must enforce the same source contract.
        Delta::validate_views(&self.current, &next).map_err(Error::Watch)?;
        let mut staged = Vec::with_capacity(self.readers.len());
        for slot in self.readers.iter().filter_map(Weak::upgrade) {
            let s = slot.borrow();
            let watch = s
                .watch
                .as_ref()
                .unwrap()
                .advance(next.clone())
                .map_err(Error::Watch)?;
            let batch = Batch::project(&watch, Some(expected), revision, s.limit)?;
            drop(s);
            staged.push((slot, Rc::new(watch), batch));
        }
        Ok(Publication {
            feed: self,
            next,
            revision,
            staged,
        })
    }
}

type Delivery = (Rc<RefCell<Slot>>, Rc<Watch>, Option<Arc<Batch>>);

pub(crate) struct Publication<'a> {
    feed: &'a mut Feed,
    next: Rc<View>,
    revision: u64,
    staged: Vec<Delivery>,
}

impl Publication<'_> {
    pub(crate) fn input(&self) -> Result<(&Watch, Option<&Batch>), Error> {
        let [(_, watch, batch)] = self.staged.as_slice() else {
            return Err(Error::Rejected(
                "a live process needs one subscription".into(),
            ));
        };
        Ok((watch, batch.as_deref()))
    }
    pub(crate) fn publish(self) -> u64 {
        let Self {
            feed,
            next,
            revision,
            staged,
        } = self;
        feed.current = next;
        feed.revision = revision;
        let mut wake = vec![];
        for (slot, watch, batch) in staged {
            let mut s = slot.borrow_mut();
            s.watch = Some(watch);
            s.pending = batch;
            if s.pending.is_none() {
                s.cursor = Some(revision)
            } else if let Some(w) = std::mem::take(&mut s.reader).upgrade() {
                wake.push(w)
            }
        }
        for w in wake {
            w.wake_by_ref()
        }
        revision
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        // Drain already published work before EOF.
        for slot in self.readers.iter().filter_map(Weak::upgrade) {
            let mut s = slot.borrow_mut();
            s.eof = true;
            let wake = std::mem::take(&mut s.reader).upgrade();
            drop(s);
            if let Some(w) = wake {
                w.wake_by_ref()
            }
        }
    }
}

/// Retries share the immutable input. The token fences old workers locally.
#[derive(Debug, Clone)]
pub struct Attempt {
    batch: Arc<Batch>,
    token: Arc<()>,
}
impl Attempt {
    pub fn batch(&self) -> &Batch {
        &self.batch
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Receipt {
    Accepted(u64),
    Duplicate(u64),
}

pub struct Subscription<S> {
    slot: Rc<RefCell<Slot>>,
    state: S,
    last: Option<Arc<()>>,
}

/// Weak control handle. Cancellation can interrupt a parked consumer.
#[derive(Clone)]
pub struct Cancellation(Link);
impl Cancellation {
    pub fn cancel(&self) {
        if let Some(slot) = self.0.upgrade() {
            let mut s = slot.borrow_mut();
            s.watch = None;
            s.pending = None;
            s.token = None;
            let wake = [std::mem::take(&mut s.reader), std::mem::take(&mut s.writer)];
            drop(s);
            for w in wake.iter().filter_map(Weak::upgrade) {
                w.wake_by_ref()
            }
        }
    }
}
impl<S> Subscription<S> {
    pub fn cancellation(&self) -> Cancellation {
        Cancellation(Rc::downgrade(&self.slot))
    }
    pub fn state(&self) -> &S {
        &self.state
    }
    pub fn cursor(&self) -> Option<u64> {
        self.slot.borrow().cursor
    }
    /// Latest published source projection, possibly ahead of the accepted cursor.
    pub fn watch(&self) -> Option<Rc<Watch>> {
        self.slot.borrow().watch.clone()
    }

    /// Distinguish an idle slot from a publisher that has finished draining.
    pub fn is_drained(&self) -> bool {
        let s = self.slot.borrow();
        s.eof && s.pending.is_none()
    }

    pub fn try_next(&mut self) -> Result<Option<Attempt>, Error> {
        let mut s = self.slot.borrow_mut();
        if s.watch.is_none() {
            return Err(Error::Closed);
        }
        if s.token.is_some() {
            return Err(Error::InFlight);
        }
        let Some(batch) = s.pending.clone() else {
            return Ok(None);
        };
        let token = Arc::new(());
        s.token = Some(token.clone());
        Ok(Some(Attempt { batch, token }))
    }

    /// A wakeup signals readiness. The slot retains the actual batch until
    /// settlement. None here means the publisher closed and the slot drained.
    pub async fn next(&mut self) -> Result<Option<Attempt>, Error> {
        let mut waiter = Waiter::default();
        poll_fn(|cx| match self.try_next() {
            Ok(None) if !self.slot.borrow().eof => {
                self.slot.borrow_mut().reader = waiter.register(cx.waker());
                Poll::Pending
            }
            other => Poll::Ready(other),
        })
        .await
    }

    pub fn retry(&mut self) -> Result<Attempt, Error> {
        let mut s = self.slot.borrow_mut();
        if s.watch.is_none() {
            return Err(Error::Closed);
        }
        if s.token.take().is_none() {
            return Err(Error::StaleAttempt);
        }
        drop(s);
        self.try_next()?.ok_or(Error::StaleAttempt)
    }

    /// S is the complete accepted record, including output references or
    /// intents. Acceptance and credit return are a single local owner step.
    /// Only the most recent receipt can be replayed.
    pub fn settle(&mut self, attempt: &Attempt, next: S) -> Result<Receipt, Error>
    where
        S: Eq,
    {
        let revision = attempt.batch.revision;
        if self
            .last
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &attempt.token))
        {
            return if self.state == next {
                Ok(Receipt::Duplicate(revision))
            } else {
                Err(Error::Conflict)
            };
        }
        let mut s = self.slot.borrow_mut();
        if s.watch.is_none() {
            return Err(Error::Closed);
        }
        if !s
            .token
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &attempt.token))
        {
            return Err(Error::StaleAttempt);
        }
        let old = std::mem::replace(&mut self.state, next);
        self.last = s.token.take();
        s.cursor = Some(revision);
        s.pending = None;
        let wake = std::mem::take(&mut s.writer).upgrade();
        drop(s);
        if let Some(w) = wake {
            w.wake_by_ref()
        }
        drop(old);
        Ok(Receipt::Accepted(revision))
    }
}
impl<S> Drop for Subscription<S> {
    fn drop(&mut self) {
        self.cancellation().cancel()
    }
}
