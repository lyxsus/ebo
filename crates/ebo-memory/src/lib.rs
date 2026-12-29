//! One memory limit for a whole Ebo process.
//!
//! A binary opts in by installing [`Counted`] as its global allocator. The
//! evaluator then stops with M009, at a source position, once the live heap
//! passes the limit. A single operation can allocate a lot between two such
//! tests, so the allocator itself ends the process an eighth above it.
//! Libraries embedding Ebo without the allocator have no limit.
//!
//! Only Rust heap memory counts. Metal buffers, mapped files, thread stacks
//! and child processes do not.
mod read;
pub use read::{CancelRead, Cancelled, ReadScope, checkpoint, read_scope};

use std::{
    alloc::{GlobalAlloc, Layout},
    cell::Cell,
    sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

// Ebo makes and frees many small blocks, which mimalloc does much faster than
// the allocators of the operating systems. For long-running services the
// system allocator can be selected without bypassing Counted or its limits.
#[cfg(not(any(target_family = "wasm", feature = "system-allocator")))]
static HEAP: Small = Small;
#[cfg(any(target_family = "wasm", feature = "system-allocator"))]
static HEAP: std::alloc::System = std::alloc::System;

#[cfg(not(any(target_family = "wasm", feature = "system-allocator")))]
struct Small;

/// Whether mimalloc aligns such a block without being asked, which is faster.
/// It aligns blocks of 16 bytes and more to 16, and smaller ones to 8.
#[cfg(not(any(target_family = "wasm", feature = "system-allocator")))]
#[inline]
fn natural(size: usize, align: usize) -> bool {
    align <= 8 || align == 16 && size >= 16
}

// SAFETY: mimalloc gives blocks of the size and alignment that it is asked for.
#[cfg(not(any(target_family = "wasm", feature = "system-allocator")))]
unsafe impl GlobalAlloc for Small {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let (size, align) = (layout.size(), layout.align());
        unsafe {
            if natural(size, align) {
                libmimalloc_sys::mi_malloc(size).cast()
            } else {
                libmimalloc_sys::mi_malloc_aligned(size, align).cast()
            }
        }
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { libmimalloc_sys::mi_zalloc_aligned(layout.size(), layout.align()).cast() }
    }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        unsafe { libmimalloc_sys::mi_free(p.cast()) }
    }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe { libmimalloc_sys::mi_realloc_aligned(p.cast(), size, layout.align()).cast() }
    }
}

pub const VARIABLE: &str = "EBO_MEMORY_LIMIT";
const FALLBACK: isize = 8 << 30;
const LEAST: isize = 16 << 20;
const NONE: isize = isize::MAX;
/// A thread shares its count in steps of this many bytes.
const STEP: usize = 4096;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static LIMIT: AtomicIsize = AtomicIsize::new(NONE);
static STOP: AtomicIsize = AtomicIsize::new(NONE);

// Most blocks are small and short-lived, so most counts cancel here. The
// cell needs neither initialization nor a destructor, which could allocate.
thread_local! {
    static PENDING: Cell<isize> = const { Cell::new(0) };
}

/// An allocator with a count of live bytes.
pub struct Counted;

#[inline]
fn count(change: isize) {
    PENDING.with(|pending| {
        let change = pending.get() + change;
        if change.unsigned_abs() < STEP {
            return pending.set(change);
        }
        pending.set(0);
        let live = LIVE.fetch_add(change, Relaxed) + change;
        if change > 0 && live > STOP.load(Relaxed) {
            stop();
        }
    })
}

/// Share the count of a thread that is about to end.
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn settle() {
    LIVE.fetch_add(PENDING.replace(0), Relaxed);
}

/// What a block of `n` bytes takes from the system: small ones carry a header
/// and round up, which adds a third to a heap full of short strings.
#[inline]
fn cost(n: usize) -> isize {
    // A layout never exceeds isize::MAX, so this wraps to a negative count at
    // worst, and the request that follows fails.
    ((n + 23) & !15) as isize
}

// Count first, so that an oversized request stops here with its reason.
fn counted(change: isize, request: impl FnOnce() -> *mut u8) -> *mut u8 {
    count(change);
    let p = request();
    if p.is_null() {
        count(-change);
    }
    p
}

// SAFETY: every request goes unchanged to `HEAP`. Counting
// neither allocates nor unwinds.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        counted(cost(layout.size()), || unsafe { HEAP.alloc(layout) })
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        counted(cost(layout.size()), || unsafe { HEAP.alloc_zeroed(layout) })
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        count(-cost(layout.size()));
        unsafe { HEAP.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // A failed call leaves the old block in place.
        counted(cost(size) - cost(layout.size()), || unsafe {
            HEAP.realloc(p, layout, size)
        })
    }
}

/// The allocator cannot return an error to its caller, and unwinding here is
/// undefined. Say why, without allocating, and leave.
#[cold]
fn stop() -> ! {
    use std::io::Write;
    let mut text = [0u8; 256];
    let mut rest = &mut text[..];
    let _ = writeln!(
        rest,
        "[M009] Ebo stopped at its memory limit of {} MiB. Set a larger one with --memory-limit SIZE or {VARIABLE}.",
        LIMIT.load(Relaxed) >> 20
    );
    let left = rest.len();
    let used = text.len() - left;
    #[cfg(unix)]
    // SAFETY: the buffer is live and initialized, and _exit runs no handlers.
    unsafe {
        libc::write(2, text.as_ptr().cast(), used);
        libc::_exit(1)
    }
    #[cfg(not(unix))]
    {
        let _ = std::io::stderr().write_all(&text[..used]);
        std::process::abort()
    }
}

#[doc(hidden)]
#[inline]
pub fn limit() -> usize {
    LIMIT.load(Relaxed).max(0).unsigned_abs()
}

/// The M009 message at an evaluator checkpoint, including a cancelled read.
#[inline]
#[doc(hidden)]
pub fn exceeded() -> Option<String> {
    lacks(0)
}

/// The same, once `more` bytes are allocated. Ask before a large step, so
/// that it fails at its source position and not in the allocator.
#[doc(hidden)]
#[inline]
pub fn lacks(more: usize) -> Option<String> {
    if BOUNDED.load(Relaxed) != 0 {
        if let Some(bound) = BOUND.get()
            && let Some(message) = bound.passed(more)
        {
            return Some(message);
        }
        if read::interrupted() {
            return Some("read cancelled".into());
        }
    }
    let limit = LIMIT.load(Relaxed);
    let live = LIVE.load(Relaxed);
    (live.saturating_add_unsigned(more) > limit).then(|| {
        format!(
            "memory limit of {} MiB reached. Keep fewer values alive, or set a larger limit with --memory-limit SIZE or {VARIABLE}",
            limit >> 20
        )
    })
}

/// What one request may use, on top of the limit of the whole process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowance {
    pub time: Option<Duration>,
    /// How far the live heap may grow. Requests that run at once share the
    /// count, so each sees what the others allocate.
    pub bytes: Option<usize>,
}

/// Active allowances and read scopes. The idle path pays one load.
static BOUNDED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct Bound {
    deadline: Option<(Instant, Duration)>,
    ceiling: Option<(isize, usize)>,
}

thread_local! {
    static BOUND: Cell<Option<Bound>> = const { Cell::new(None) };
    /// Why the allowance ran out, kept since the heap shrinks again afterwards.
    static PASSED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

impl Bound {
    #[inline]
    fn late(self) -> Option<String> {
        let (deadline, time) = self.deadline?;
        (Instant::now() >= deadline)
            .then(|| format!("time limit of {} s reached", time.as_secs_f64()))
    }
    #[inline]
    fn full(self, more: usize) -> Option<String> {
        let (ceiling, bytes) = self.ceiling?;
        (LIVE.load(Relaxed).saturating_add_unsigned(more) > ceiling).then(|| {
            format!(
                "memory limit of {} MiB for one request reached",
                bytes >> 20
            )
        })
    }
    #[inline]
    fn passed(self, more: usize) -> Option<String> {
        if let Some(message) = self.late() {
            PASSED.set(Some("time"));
            return Some(message);
        }
        let message = self.full(more)?;
        PASSED.set(Some("memory"));
        Some(message)
    }
}

/// Run `work` under an allowance. The evaluator on this thread stops with M009
/// between two steps once it has used it up, so one large operation finishes
/// first. The second value says whether that happened, and why.
pub fn within<T>(allowance: Allowance, work: impl FnOnce() -> T) -> (T, Option<String>) {
    if allowance == Allowance::default() {
        return (work(), None);
    }
    // Restored also if the work panics, since the thread is used again.
    struct Restore(Option<Bound>, Option<&'static str>);
    impl Drop for Restore {
        fn drop(&mut self) {
            BOUND.set(self.0);
            PASSED.set(self.1);
            BOUNDED.fetch_sub(1, Relaxed);
        }
    }
    let bound = Bound {
        deadline: allowance
            .time
            .and_then(|t| Some((Instant::now().checked_add(t)?, t))),
        ceiling: allowance
            .bytes
            .map(|n| (LIVE.load(Relaxed).saturating_add_unsigned(n), n)),
    };
    BOUNDED.fetch_add(1, Relaxed);
    let _restore = Restore(BOUND.replace(Some(bound)), PASSED.replace(None));
    let done = work();
    let why = PASSED.get().map(|what| match what {
        "time" => format!(
            "time limit of {} s reached",
            allowance.time.unwrap_or_default().as_secs_f64()
        ),
        _ => format!(
            "memory limit of {} MiB for one request reached",
            allowance.bytes.unwrap_or_default() >> 20
        ),
    });
    (done, why)
}

/// A size such as `512M`, `8G` or a number of bytes.
pub fn size(text: &str) -> Result<usize, String> {
    Ok(parse(text)?.unsigned_abs())
}

/// Read a size such as `512M`, `8G` or a number of bytes. `none` is no limit.
fn parse(text: &str) -> Result<isize, String> {
    if text == "none" {
        return Ok(NONE);
    }
    let (digits, shift) = match text.as_bytes().last() {
        Some(b'K' | b'k') => (&text[..text.len() - 1], 10),
        Some(b'M' | b'm') => (&text[..text.len() - 1], 20),
        Some(b'G' | b'g') => (&text[..text.len() - 1], 30),
        _ => (text, 0),
    };
    digits
        .parse::<isize>()
        .ok()
        .filter(|_| digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.checked_mul(1 << shift))
        .filter(|&n| n >= LEAST)
        .ok_or_else(|| {
            format!(
                "invalid memory limit {text:?}. Use a size from 16M, such as 512M or 8G, or none"
            )
        })
}

/// Physical memory, or the container's share of it when that is smaller.
fn physical() -> Option<isize> {
    #[cfg(unix)]
    // SAFETY: sysconf only reads system configuration.
    let total = unsafe {
        let (pages, size) = (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        );
        isize::try_from(pages)
            .ok()
            .zip(isize::try_from(size).ok())
            .and_then(|(n, size)| n.checked_mul(size))
            .filter(|&n| n > 0)
    };
    #[cfg(not(unix))]
    let total: Option<isize> = None;
    let group = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/sys/fs/cgroup/memory.max")
            .ok()
            .and_then(|s| s.trim().parse().ok())
    } else {
        None
    };
    total.into_iter().chain(group).min()
}

/// Apply an explicit size, else `EBO_MEMORY_LIMIT`, else three quarters of
/// physical memory. Call once, before starting work.
pub fn configure(explicit: Option<&str>) -> Result<(), String> {
    let limit = match explicit {
        Some(text) => parse(text)?,
        None => match std::env::var(VARIABLE) {
            Ok(text) => parse(&text).map_err(|e| format!("{VARIABLE}: {e}"))?,
            Err(std::env::VarError::NotPresent) => {
                physical().map_or(FALLBACK, |n| (n / 4 * 3).max(LEAST))
            }
            Err(e) => return Err(format!("{VARIABLE}: {e}")),
        },
    };
    LIMIT.store(limit, Relaxed);
    STOP.store(limit.saturating_add(limit / 8), Relaxed);
    Ok(())
}

/// The value that gives a child process the same limit.
pub fn inherited() -> String {
    match LIMIT.load(Relaxed) {
        NONE => "none".into(),
        n => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Allowance, lacks, parse, within};
    use std::time::Duration;

    #[test]
    fn an_allowance_ends_with_its_work() {
        let none = Allowance {
            time: Some(Duration::ZERO),
            bytes: None,
        };
        let (inside, why) = within(none, || lacks(0));
        assert!(inside.is_some() && why.is_some());
        assert_eq!(lacks(0), None);
    }

    #[test]
    fn nested_allowances_restore_the_callers_reason() {
        let quota = |mib: usize| Allowance {
            time: None,
            bytes: Some(mib << 20),
        };
        let ((_, inner), outer) = within(quota(100), || within(quota(1), || lacks(2 << 20)));
        assert!(inner.is_some());
        assert_eq!(outer, None);

        let (_, outer) = within(quota(1), || {
            assert!(lacks(2 << 20).is_some());
            assert_eq!(within(quota(100), || ()).1, None);
        });
        assert!(outer.is_some());
    }

    #[test]
    fn panic_in_inner_allowance_restores_outer_reason() {
        let quota = Allowance {
            time: None,
            bytes: Some(1 << 20),
        };
        let (_, outer) = within(quota, || {
            assert!(lacks(2 << 20).is_some());
            let panic = std::panic::catch_unwind(|| within(quota, || panic!("inner")));
            assert!(panic.is_err());
        });
        assert!(outer.is_some());
    }

    #[test]
    fn sizes_are_explicit_and_bounded() {
        assert_eq!(parse("16777216"), Ok(16 << 20));
        assert_eq!(parse("512M"), Ok(512 << 20));
        assert_eq!(parse("8g"), Ok(8 << 30));
        assert_eq!(parse("none"), Ok(isize::MAX));
        for bad in [
            "",
            "G",
            "0",
            "1M",
            "-1G",
            "+1G",
            "8GB",
            "1.5G",
            "99999999999G",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
