//! Threads that share one small job after another. A decoder runs a matrix
//! product every fraction of a millisecond, and waking a sleeping thread takes
//! about as long as its part of one. These stay awake for a moment after each
//! job, so that the next one starts at once.
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{
        Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

/// How long a thread looks for the next job before it sleeps.
const AWAKE: Duration = Duration::from_micros(500);

type Work<'a> = &'a (dyn Fn(usize) + Sync);

#[derive(Default)]
struct Hands {
    /// Held by the thread whose job runs.
    leader: Mutex<()>,
    /// The number of the job, how many parts it has, and how many are taken.
    /// Whoever takes a part knows that the job goes on until the part is done.
    ticket: AtomicU64,
    work: AtomicPtr<Work<'static>>,
    done: AtomicUsize,
    failed: AtomicBool,
    sleeping: AtomicUsize,
    bed: Mutex<()>,
    bell: Condvar,
}

/// The most parts of one job.
const MOST: usize = u16::MAX as usize;

/// The next part of a ticket, if one is left.
fn left(ticket: u64) -> Option<usize> {
    let (count, next) = (ticket >> 16 & 0xffff, ticket & 0xffff);
    (next < count).then_some(next as usize)
}

impl Hands {
    /// Do one part. Whether there was one.
    fn help(&self) -> bool {
        let ticket = self.ticket.load(SeqCst);
        let Some(part) = left(ticket) else {
            return false;
        };
        let taken = (self.ticket).compare_exchange(ticket, ticket + 1, SeqCst, SeqCst);
        if taken.is_ok() {
            // SAFETY: `share` returns only once this part is done too, and
            // its work outlives that call.
            let work = unsafe { *self.work.load(SeqCst) };
            if catch_unwind(AssertUnwindSafe(|| work(part))).is_err() {
                self.failed.store(true, SeqCst);
            }
            self.done.fetch_add(1, SeqCst);
        }
        true
    }

    fn serve(&self) {
        loop {
            let mut start = Instant::now();
            let mut turns = 0;
            while start.elapsed() < AWAKE {
                if self.help() {
                    start = Instant::now();
                }
                turns += 1;
                pause(turns);
            }
            let bed = self.bed.lock().unwrap_or_else(|e| e.into_inner());
            self.sleeping.fetch_add(1, SeqCst);
            // A leader that saw nobody asleep has set its ticket already.
            if left(self.ticket.load(SeqCst)).is_none() {
                drop(self.bell.wait(bed));
            }
            self.sleeping.fetch_sub(1, SeqCst);
        }
    }

    fn lead(&self, count: usize, work: Work<'_>) {
        let work = std::ptr::from_ref(&work).cast_mut().cast();
        self.work.store(work, SeqCst);
        self.done.store(0, SeqCst);
        let job = (self.ticket.load(SeqCst) >> 32) + 1;
        self.ticket.store(job << 32 | (count as u64) << 16, SeqCst);
        if self.sleeping.load(SeqCst) > 0 {
            let bed = self.bed.lock().unwrap_or_else(|e| e.into_inner());
            self.bell.notify_all();
            drop(bed);
        }
        while self.help() {}
        let mut turns = 0;
        while self.done.load(SeqCst) < count {
            turns += 1;
            pause(turns);
        }
    }
}

/// Wait a little, and let other threads run if it takes longer.
fn pause(turns: u32) {
    if turns.is_multiple_of(64) {
        std::thread::yield_now();
    } else {
        std::hint::spin_loop();
    }
}

/// Run `work` for each number below `count`, on `threads` threads with this
/// one. Whether they were free to.
pub(super) fn share(threads: usize, count: usize, work: Work<'_>) -> bool {
    static HANDS: OnceLock<Option<&'static Hands>> = OnceLock::new();
    if threads < 2 || count > MOST {
        return false;
    }
    let start = || {
        let hands: &'static Hands = Box::leak(Box::default());
        for _ in 1..threads {
            let thread = std::thread::Builder::new().name("ebo-kernel".into());
            thread.spawn(|| hands.serve()).ok()?;
        }
        Some(hands)
    };
    let Some(hands) = HANDS.get_or_init(start) else {
        return false;
    };
    // A job inside a job, or one of another thread, goes elsewhere.
    let Ok(leader) = hands.leader.try_lock() else {
        return false;
    };
    hands.lead(count, work);
    let failed = hands.failed.swap(false, SeqCst);
    drop(leader);
    if failed {
        resume_unwind(Box::new("a part of a matrix product failed"));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_runs_once_in_job_after_job() {
        for round in 0..20_000 {
            let count = 1 + round % 9;
            let parts: Vec<_> = (0..count).map(|_| AtomicUsize::new(0)).collect();
            let work = |i: usize| {
                parts[i].fetch_add(1, SeqCst);
                // Nobody is free for a job inside this one.
                assert!(!share(4, 2, &|_| ()));
            };
            if share(4, count, &work) {
                assert!(parts.iter().all(|n| n.load(SeqCst) == 1));
            }
            if round % 5000 == 0 {
                std::thread::sleep(2 * AWAKE);
            }
        }
        let failing = || share(4, 8, &|i| assert!(i != 5));
        assert!(catch_unwind(failing).is_err());
        assert!(share(4, 8, &|_| ()));
    }
}
