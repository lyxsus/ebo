//! Long list expressions on several cores.
//!
//! The values of a program belong to one thread, because their counts of users
//! are not atomic. Another thread can still read them while the evaluator
//! waits. So this is only for code that never copies or drops a value that it
//! did not make, other than a number, a Boolean or null.
//!
//! The code refers to its unit's own memory by address, so each thread needs a
//! unit of its own. They get compiled once a loop turns out to be long.
use super::*;
use std::{
    mem::ManuallyDrop,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::Instant,
};

/// Work left that pays for compiling the code for the other threads.
const COMPILE: Duration = Duration::from_millis(4);
/// Work left that pays for starting the threads.
const SHARE: Duration = Duration::from_micros(600);
/// How long to go on alone before looking again whether the others are ready.
const LOOK: Duration = Duration::from_micros(200);
/// Parts of a loop for each thread, since some items take longer than others.
const PARTS: usize = 16;
const STACK: usize = 8 << 20;
/// How deep the values are that two threads compare at the same time.
const NESTED: usize = 64;

/// The units of the other threads.
#[derive(Default)]
pub(super) enum Crew {
    /// No loop was long enough so far.
    #[default]
    Unknown,
    Waiting(Vec<Waiting>),
    Ready(Vec<Unit>),
    /// They cannot run this code.
    Never,
}

impl Slot {
    /// Run a loop step by step, to see how long it takes. Adds to the list that
    /// is open.
    pub(super) fn steps(
        &self,
        unit: &Unit,
        run: &Run<'_, '_>,
        (root, frame): (Root<'_>, &Rc<Frame>),
        items: &[Value],
    ) -> Option<Value> {
        let mut left = items;
        let mut size = (items.len() / 64).max(1);
        loop {
            let (now, later) = left.split_at(size.min(left.len()));
            let start = Instant::now();
            let done = unit.some(run, now, &self.misses)?;
            left = later;
            if left.is_empty() {
                return Some(done);
            }
            let each = start.elapsed() / now.len() as u32;
            let rest = each.saturating_mul(u32::try_from(left.len()).unwrap_or(u32::MAX));
            size *= 2;
            if rest < SHARE || !self.hire(rest, run, (root, frame)) {
                continue;
            }
            if let Crew::Ready(crew) = &*self.crew.borrow()
                && share(unit, crew, run, frame, left).is_some()
            {
                return Some(done);
            }
            if matches!(&*self.crew.borrow(), Crew::Ready(_)) {
                // This thread may have more stack, or the evaluator an error.
                *self.crew.borrow_mut() = Crew::Never;
            }
            let few = LOOK.as_nanos() / each.as_nanos().max(1);
            size = size.min(usize::try_from(few).unwrap_or(usize::MAX)).max(1);
        }
    }

    /// Get units for the other threads if that much work is worth it. Whether
    /// they are ready or will be.
    fn hire(
        &self,
        rest: Duration,
        run: &Run<'_, '_>,
        (root, frame): (Root<'_>, &Rc<Frame>),
    ) -> bool {
        let mut crew = self.crew.borrow_mut();
        match &mut *crew {
            Crew::Never => return false,
            Crew::Ready(_) => return true,
            Crew::Unknown if rest < COMPILE => return false,
            Crew::Unknown => {
                let others = crate::join::cores() - 1;
                let units = plan(run, root, frame).and_then(|mut plan| {
                    plan.crew = true;
                    let units = (0..others).map(|_| begin(&mut plan));
                    units.collect::<Option<Vec<_>>>()
                });
                let units = units
                    .filter(|units| !units.is_empty() && units.iter().all(|unit| unit.parts.apart));
                *crew = units.map_or(Crew::Never, Crew::Waiting);
            }
            Crew::Waiting(units) => {
                // The compiler takes them in order.
                let compiled = match units.last().map(|unit| unit.answer.try_recv()) {
                    Some(Err(TryRecvError::Empty)) => return true,
                    Some(Ok(compiled)) => Some(compiled),
                    _ => None,
                };
                let last = compiled.zip(units.pop());
                let last = last.and_then(|(compiled, unit)| Unit::new(&compiled, unit.parts));
                let others = std::mem::take(units).into_iter();
                let others = others.map(|unit| Unit::new(&unit.answer.recv().ok()?, unit.parts));
                let all = others.chain([last]).collect::<Option<Vec<_>>>();
                *crew = all.map_or(Crew::Never, Crew::Ready);
            }
        }
        !matches!(&*crew, Crew::Never)
    }
}

/// What a thread needs. The evaluator's thread waits until all have ended.
struct Hand<'a> {
    unit: &'a Unit,
    items: &'a [Value],
}

// SAFETY: one thread alone uses the unit. The code of a crew only reads the
// items and what they reach, and nothing changes them in the meantime.
unsafe impl Send for Hand<'_> {}

/// The plain values that a part of a loop made, and how much of the budget
/// it used.
struct Part(Vec<Value>, usize);

// SAFETY: `Unit::part` checks that no value here has a count of its users.
unsafe impl Send for Part {}
unsafe impl Sync for Part {}

/// Run the rest of a loop on all threads and add to the list that is open.
/// `None` leaves that list as it was.
fn share(
    unit: &Unit,
    crew: &[Unit],
    run: &Run<'_, '_>,
    frame: &Rc<Frame>,
    items: &[Value],
) -> Option<()> {
    for unit in crew {
        unit.enter(run, Some(frame))?;
    }
    let budget = unit.parts.limits.budget.get();
    let depth = Depth::of(run);
    let size = items.len().div_ceil(PARTS * (crew.len() + 1));
    let parts: Vec<_> = (items.chunks(size))
        .map(|_| OnceLock::<Part>::new())
        .collect();
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let work = |hand: Hand<'_>| {
        let Hand { unit, items } = hand;
        while !failed.load(Relaxed) {
            let at = next.fetch_add(1, Relaxed);
            let Some(items) = items.chunks(size).nth(at) else {
                break;
            };
            match unit.part(depth, budget, items) {
                Some(part) => drop(parts[at].set(part)),
                None => failed.store(true, Relaxed),
            }
        }
    };
    let work = &work;
    let own = unit.parts.arena.building.take();
    thread::scope(|scope| {
        for unit in crew {
            let hand = Hand { unit, items };
            let thread = thread::Builder::new().name("ebo loop".into());
            let started = thread.stack_size(STACK).spawn_scoped(scope, move || {
                work(hand);
                crate::memory::settle();
            });
            if started.is_err() {
                break;
            }
        }
        work(Hand { unit, items });
    });
    *unit.parts.arena.building.borrow_mut() = own;
    unit.parts.limits.budget.set(budget);
    let parts: Option<Vec<_>> = parts.into_iter().map(OnceLock::into_inner).collect();
    let parts = parts.filter(|_| !failed.into_inner())?;
    let used = parts
        .iter()
        .try_fold(0usize, |sum, part| sum.checked_add(part.1))?;
    let rest = budget.checked_sub(used)?;
    let mut building = unit.parts.arena.building.borrow_mut();
    let list = building.last_mut()?;
    let more: usize = parts.iter().map(|part| part.0.len()).sum();
    if crate::memory::lacks(more * size_of::<Value>()).is_some() {
        return None;
    }
    list.reserve(more);
    for mut part in parts {
        list.append(&mut part.0);
    }
    unit.parts.limits.budget.set(rest);
    Some(())
}

impl Unit {
    /// What a loop makes from some items.
    fn part(&self, depth: Depth, budget: usize, items: &[Value]) -> Option<Part> {
        self.parts.limits.budget.set(budget);
        self.parts.arena.building.borrow_mut().push(Box::default());
        let done = self.run(depth, &[items.as_ptr() as u64, items.len() as u64]);
        let made = self.parts.arena.building.take().pop();
        let made = *done.and(made)?;
        let fits = made.iter().all(simple) && crate::memory::exceeded().is_none();
        fits.then(|| Part(made, budget - self.parts.limits.budget.get()))
    }
}

/// Whether a copy of the value changes no count of users.
fn simple(v: &Value) -> bool {
    matches!(v, Value::Integer(_) | Value::Bool(_) | Value::Null)
}

/// Whether that holds for all values in some words.
pub(super) unsafe fn plain(sorts: &[Sort], words: *const u64) -> bool {
    (sorts.iter().enumerate())
        .all(|(i, sort)| !sort.held() || simple(unsafe { &*(*words.add(i) as *const Value) }))
}

/// Add an item. 0 at the memory limit, and for a value that has users.
pub(super) unsafe extern "C" fn append(list: *mut Vec<Value>, v: *const Value) -> i64 {
    let v = unsafe { &*v };
    if !simple(v) {
        return 0;
    }
    unsafe { add(list, v.clone()) }
}

/// Whether two values are the same, without a copy of any part, or 0 if only
/// the evaluator's thread can say.
pub(super) unsafe extern "C" fn equal(a: *const Value, b: *const Value) -> i64 {
    let (a, b) = unsafe { (&*a, &*b) };
    same(a, b, NESTED).map_or(0, |same| 1 + i64::from(same))
}

fn same(a: &Value, b: &Value, deep: usize) -> Option<bool> {
    let deep = deep.checked_sub(1)?;
    let all = |xs: &[Value], ys: &[Value]| {
        for (x, y) in xs.iter().zip(ys) {
            if !same(x, y, deep)? {
                return Some(false);
            }
        }
        Some(true)
    };
    Some(match (a, b) {
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Integer(a), Value::Integer(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Null, Value::Null) => true,
        (Value::List(a), Value::List(b)) => a.len() == b.len() && all(a, b)?,
        (Value::Tuple(a), Value::Tuple(b)) => a.len() == b.len() && all(a, b)?,
        (Value::Record(a), Value::Record(b)) => {
            a.len() == b.len() && a.keys().eq(b.keys()) && {
                let mut pairs = a.values().zip(b.values());
                pairs.try_fold(true, |all, (x, y)| Some(all && same(x, y, deep)?))?
            }
        }
        _ => return None,
    })
}

/// Call a function that only reads its arguments with values that stay where
/// they are.
pub(super) unsafe fn lent(
    sorts: &[Sort],
    words: *const u64,
    f: impl FnOnce(&mut [Value]) -> Option<Value>,
) -> Option<Value> {
    let item = |(i, sort): (usize, &Sort)| unsafe {
        let word = *words.add(i);
        ManuallyDrop::new(match sort {
            Sort::Integer => Value::Integer(word as i64),
            Sort::Boolean => Value::Bool(word != 0),
            _ => std::ptr::read(word as *const Value),
        })
    };
    let mut args: Vec<_> = sorts.iter().enumerate().map(item).collect();
    // SAFETY: `ManuallyDrop` has the layout of what is in it. The function
    // changes none of the values, and nothing drops these copies.
    f(unsafe { std::slice::from_raw_parts_mut(args.as_mut_ptr().cast(), args.len()) })
}
