//! Cooperative cancellation for a single synchronous read.
use super::BOUNDED;
use std::{
    cell::RefCell,
    sync::{
        Arc, Weak,
        atomic::{
            AtomicU8,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
};

const OPEN: u8 = 0;
const REQUESTED: u8 = 1;
const EVALUATOR: u8 = 2;
const HOST: u8 = 3;
const CLOSED: u8 = 4;

/// Where the read first observed cancellation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancelled {
    /// The callback was never entered.
    Before,
    /// A native evaluator check stopped the read.
    Evaluator,
    /// A host [`checkpoint`] observed the request.
    Host,
    /// Cancellation won before the result was accepted, without an earlier check.
    Completion,
}

/// One read. Move it to the worker that evaluates the query.
#[must_use]
pub struct ReadScope(Arc<AtomicU8>);

/// A weak signal for one read, independent of worker lifetime and reuse.
#[derive(Clone)]
pub struct CancelRead(Weak<AtomicU8>);

/// Create a single-use read scope and its revocable cancellation signal.
pub fn read_scope() -> (ReadScope, CancelRead) {
    let state = Arc::new(AtomicU8::new(OPEN));
    let signal = CancelRead(Arc::downgrade(&state));
    (ReadScope(state), signal)
}

impl CancelRead {
    /// True only for the first live request. The worker can still be running.
    pub fn cancel(&self) -> bool {
        self.0.upgrade().is_some_and(|state| {
            state
                .compare_exchange(OPEN, REQUESTED, AcqRel, Acquire)
                .is_ok()
        })
    }
}

impl Drop for ReadScope {
    fn drop(&mut self) {
        // A signal may already have upgraded its weak reference. Revoke it
        // even if this scope was discarded before entry or its work panicked.
        self.0.store(CLOSED, Release);
    }
}

thread_local! {
    static READS: RefCell<Vec<Arc<AtomicU8>>> = const { RefCell::new(Vec::new()) };
}

struct Installed;

impl Drop for Installed {
    fn drop(&mut self) {
        READS.with_borrow_mut(|stack| stack.pop());
        BOUNDED.fetch_sub(1, Relaxed);
    }
}

fn outcome(phase: u8) -> Result<(), Cancelled> {
    match phase {
        OPEN => Ok(()),
        REQUESTED => Err(Cancelled::Completion),
        EVALUATOR => Err(Cancelled::Evaluator),
        HOST => Err(Cancelled::Host),
        _ => unreachable!("closed read on the active stack"),
    }
}

impl ReadScope {
    /// Run a pure read on the calling thread. Nested reads also observe
    /// cancellation of their parents. A signal cannot interrupt blocking
    /// work, propagate to independent threads, or roll back side effects.
    pub fn run<T>(self, work: impl FnOnce() -> T) -> Result<T, Cancelled> {
        if self.0.load(Acquire) != OPEN || checkpoint().is_err() {
            return Err(Cancelled::Before);
        }
        READS.with_borrow_mut(|stack| stack.push(self.0.clone()));
        BOUNDED.fetch_add(1, Relaxed);
        let installed = Installed;
        let value = work();
        // This swap and cancel's compare_exchange decide which won. Restore
        // the parent before dropping a discarded result (its Drop may poll).
        let phase = self.0.swap(CLOSED, AcqRel);
        drop(installed);
        outcome(phase)?;
        READS.with_borrow(|stack| {
            for parent in stack.iter().rev() {
                outcome(parent.load(Acquire))?;
            }
            Ok(())
        })?;
        Ok(value)
    }
}

#[inline]
fn poll(site: u8) -> Result<(), Cancelled> {
    // Another TLS destructor may poll after the worker's stack is gone.
    READS
        .try_with(|stack| {
            for state in stack.borrow().iter().rev() {
                match state.load(Acquire) {
                    OPEN => continue,
                    REQUESTED => {
                        // Only this thread observes or completes the scope.
                        // Signals can only transition OPEN to REQUESTED.
                        state.store(site, Release);
                        return outcome(site);
                    }
                    phase => return outcome(phase),
                }
            }
            Ok(())
        })
        .unwrap_or(Ok(()))
}

/// Poll from host-side conversion or serialization on the read worker.
pub fn checkpoint() -> Result<(), Cancelled> {
    poll(HOST)
}

#[inline]
pub(super) fn interrupted() -> bool {
    poll(EVALUATOR).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Allowance, exceeded, lacks, within};
    use std::{panic::catch_unwind, sync::Barrier, thread, time::Duration};

    #[test]
    fn pre_cancel_and_revocation_never_enter_work() {
        let (scope, signal) = read_scope();
        assert!(signal.clone().cancel());
        assert!(!signal.cancel());
        assert_eq!(
            scope.run(|| unreachable!()),
            Err::<(), _>(Cancelled::Before)
        );
        assert!(signal.0.upgrade().is_none());

        let (scope, signal) = read_scope();
        let pending = signal.0.upgrade().unwrap();
        drop(scope);
        assert!(!signal.cancel());
        drop(pending);
        assert!(signal.0.upgrade().is_none());
    }

    #[test]
    fn only_one_request_wins_and_other_workers_are_independent() {
        let (scope, signal) = read_scope();
        let barrier = Barrier::new(9);
        let result = scope.run(|| {
            thread::scope(|s| {
                let workers: Vec<_> = (0..8)
                    .map(|_| {
                        s.spawn(|| {
                            barrier.wait();
                            let won = signal.cancel();
                            assert_eq!(checkpoint(), Ok(()));
                            assert_eq!(exceeded(), None);
                            won
                        })
                    })
                    .collect();
                barrier.wait();
                assert_eq!(
                    workers
                        .into_iter()
                        .map(|h| h.join().unwrap())
                        .filter(|won| *won)
                        .count(),
                    1
                );
            });
            assert_eq!(checkpoint(), Err(Cancelled::Host));
            assert!(exceeded().is_some());
        });
        assert_eq!(result, Err(Cancelled::Host));
        assert!(!signal.cancel());
    }

    #[test]
    fn completion_and_the_signal_have_one_winner() {
        for _ in 0..64 {
            let (scope, signal) = read_scope();
            let barrier = Barrier::new(2);
            thread::scope(|s| {
                let worker = s.spawn(|| {
                    barrier.wait();
                    signal.cancel()
                });
                let result = scope.run(|| {
                    barrier.wait();
                    42
                });
                assert_eq!(
                    result,
                    if worker.join().unwrap() {
                        Err(Cancelled::Completion)
                    } else {
                        Ok(42)
                    }
                );
                assert!(!signal.cancel());
            });
        }
    }

    #[test]
    fn nested_reads_observe_only_their_own_and_enclosing_signals() {
        let (outer, stop_outer) = read_scope();
        let result = outer.run(|| {
            let (inner, stop) = read_scope();
            assert_eq!(
                inner.run(|| {
                    assert!(stop.cancel());
                    assert!(lacks(128).is_some());
                    assert_eq!(checkpoint(), Err(Cancelled::Evaluator));
                }),
                Err(Cancelled::Evaluator)
            );
            assert!(checkpoint().is_ok());
            let (child, stale) = read_scope();
            assert_eq!(
                child.run(|| {
                    assert!(stop_outer.cancel());
                    assert_eq!(checkpoint(), Err(Cancelled::Host));
                }),
                Err(Cancelled::Host)
            );
            assert!(!stale.cancel());
            assert_eq!(
                read_scope().0.run(|| unreachable!()),
                Err::<(), _>(Cancelled::Before)
            );
        });
        assert_eq!(result, Err(Cancelled::Host));
        assert_eq!(checkpoint(), Ok(()));
    }

    #[test]
    fn parent_cancellation_at_child_completion_discards_the_result() {
        struct Discard;
        impl Drop for Discard {
            fn drop(&mut self) {
                assert_eq!(checkpoint(), Err(Cancelled::Host));
            }
        }
        let (outer, cancel) = read_scope();
        let result = outer.run(|| {
            let (child, _) = read_scope();
            let child_result = child.run(|| {
                assert!(cancel.cancel());
                Discard
            });
            assert!(matches!(child_result, Err(Cancelled::Completion)));
        });
        assert_eq!(result, Err(Cancelled::Host));
    }

    #[test]
    fn success_error_panic_and_cancellation_retire_the_signal() {
        let (outer, live) = read_scope();
        assert_eq!(
            outer.run(|| {
                let (ok, a) = read_scope();
                assert_eq!(ok.run(|| 4), Ok(4));
                let (error, b) = read_scope();
                assert_eq!(error.run(|| Err::<(), _>(7)), Ok(Err(7)));
                let (panic, c) = read_scope();
                assert!(catch_unwind(|| panic.run(|| panic!("read failed"))).is_err());
                let (late, d) = read_scope();
                assert_eq!(
                    late.run(|| {
                        assert!(d.cancel());
                        5
                    }),
                    Err(Cancelled::Completion)
                );
                read_scope()
                    .0
                    .run(|| {
                        for stale in [a, b, c, d] {
                            assert!(!stale.cancel());
                        }
                        assert_eq!(checkpoint(), Ok(()));
                    })
                    .unwrap();
                assert!(live.cancel());
                assert_eq!(checkpoint(), Err(Cancelled::Host));
            }),
            Err(Cancelled::Host)
        );
        assert_eq!(checkpoint(), Ok(()));
    }

    #[test]
    fn expired_allowance_keeps_its_reason_during_cancellation() {
        let (scope, signal) = read_scope();
        let expired = Allowance {
            time: Some(Duration::ZERO),
            bytes: None,
        };
        let (result, reason) = within(expired, || {
            scope.run(|| {
                assert!(signal.cancel());
                assert_eq!(exceeded().as_deref(), Some("time limit of 0 s reached"));
            })
        });
        assert_eq!(reason.as_deref(), Some("time limit of 0 s reached"));
        // The allowance fired first. Only completion observed cancellation.
        assert_eq!(result, Err(Cancelled::Completion));
    }

    #[test]
    fn allowance_reasons_are_independent() {
        for allowance in [
            Allowance {
                time: Some(Duration::ZERO),
                bytes: None,
            },
            Allowance {
                time: None,
                bytes: Some(1 << 20),
            },
        ] {
            let (scope, _) = read_scope();
            let (problem, why) = within(allowance, || scope.run(|| lacks(2 << 20)).unwrap());
            assert!(why.is_some());
            assert_eq!(problem, why);
        }
        let (scope, stop) = read_scope();
        let (cancelled, why) = within(
            Allowance {
                time: Some(Duration::from_secs(60)),
                bytes: None,
            },
            || {
                scope.run(|| {
                    assert!(stop.cancel());
                    assert!(exceeded().is_some());
                })
            },
        );
        assert_eq!(cancelled, Err(Cancelled::Evaluator));
        assert_eq!(why, None);
    }
}
