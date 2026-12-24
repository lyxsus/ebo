//! Copies of values on several threads at once.
//!
//! The counts of owners in values are plain numbers. While several threads run,
//! none of them changes a count of a value that was there before: it notes the
//! change here, and one thread settles the notes when the others have ended.
//! Values that a thread makes itself are marked in their count. Only that
//! thread sees them, so it counts and drops those as usual.
use super::super::super::super::{Fields, Items, Value};
use crate::exact::Atom;
use std::{
    cell::{Cell, RefCell},
    mem::ManuallyDrop,
    rc::Rc,
};

/// Marks the count of a value that belongs to one thread.
const OWN: usize = 1 << 62;
/// Places for changes at the start. There are always a power of two.
const LEAST: usize = 1024;

type Owners = Cell<usize>;
type Names = Rc<Vec<String>>;

#[derive(Default)]
pub(super) struct Ledger(RefCell<Changes>);

/// The changes by the address of their count. Most cancel out, since most
/// values that a loop makes are gone soon.
#[derive(Default)]
struct Changes {
    /// No address is zero, so that stands for a free place. The others follow
    /// one another from where their address leads.
    places: Vec<(usize, isize)>,
    used: usize,
}

impl Changes {
    #[inline]
    fn add(&mut self, at: usize, change: isize) {
        if 2 * self.used >= self.places.len() {
            self.grow();
        }
        let last = self.places.len() - 1;
        let mut i = at.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
        loop {
            let place = &mut self.places[i & last];
            if place.0 == at {
                place.1 += change;
                return;
            }
            if place.0 == 0 {
                *place = (at, change);
                self.used += 1;
                return;
            }
            i += 1;
        }
    }

    #[cold]
    fn grow(&mut self) {
        let old = std::mem::take(&mut self.places);
        let left = old.iter().filter(|place| place.1 != 0).count();
        let room = (4 * left).next_power_of_two().max(LEAST);
        self.places = vec![(0, 0); room];
        self.used = 0;
        for (at, change) in old {
            if change != 0 {
                self.add(at, change);
            }
        }
    }
}

/// From the start of a shared allocation, where the count is, to what it holds.
pub(super) const COUNTS: i32 = 16;

/// The count of a shared allocation. Machine code measures where it is, and no
/// thread starts if it is elsewhere.
fn owners<T: ?Sized>(shared: &Rc<T>) -> &Owners {
    const { assert!(align_of::<usize>() == 8) };
    let start = Rc::as_ptr(shared)
        .cast::<u8>()
        .wrapping_sub(COUNTS as usize);
    // SAFETY: see above.
    unsafe { &*start.cast::<Owners>() }
}

/// The count of a value that has one, if threads can share its kind.
enum Kind<'a> {
    /// Copies have memory of their own, or an atomic count.
    Plain,
    Counted(&'a Owners),
    Other,
}

fn kind(v: &Value) -> Kind<'_> {
    match v {
        Value::Null
        | Value::Bool(_)
        | Value::Integer(_)
        | Value::Float(_)
        | Value::Iri(_)
        | Value::Vocabulary(_)
        | Value::Term(_) => Kind::Plain,
        Value::Exact(atom) if matches!(**atom, Atom::Num(_) | Atom::Decimal(..)) => Kind::Plain,
        Value::String(text) => match text.shared() {
            Some(text) => Kind::Counted(owners(text)),
            None => Kind::Plain,
        },
        Value::List(items) | Value::Tuple(items) => Kind::Counted(items.block().owners()),
        Value::Record(fields) => Kind::Counted(fields.block().owners()),
        _ => Kind::Other,
    }
}

fn mine(owners: &Owners) -> bool {
    owners.get() & OWN != 0
}

/// Mark a new count. Whether it was not marked yet.
fn mark(owners: &Owners) -> bool {
    let new = !mine(owners);
    owners.set(owners.get() | OWN);
    new
}

impl Ledger {
    fn note(&self, owners: &Owners, change: isize) {
        (self.0.borrow_mut()).add(std::ptr::from_ref(owners) as usize, change);
    }

    /// Count one more owner.
    fn more_owners(&self, owners: &Owners) {
        if mine(owners) {
            owners.set(owners.get() + 1);
        } else {
            self.note(owners, 1);
        }
    }

    /// Count one owner less. Whether that was the last one.
    fn fewer_owners(&self, owners: &Owners) -> bool {
        if !mine(owners) {
            self.note(owners, -1);
            return false;
        }
        owners.set(owners.get() - 1);
        owners.get() == OWN
    }

    /// Another owner of a value, unless only one thread may have it.
    pub(super) fn copy(&self, v: &Value) -> Option<Value> {
        match kind(v) {
            Kind::Plain => Some(v.clone()),
            Kind::Counted(owners) => {
                self.more_owners(owners);
                // SAFETY: the owner that this adds has been counted.
                Some(unsafe { std::ptr::read(v) })
            }
            Kind::Other => None,
        }
    }

    fn copies<'a>(&'a self, all: &'a [Value]) -> Option<impl ExactSizeIterator<Item = Value> + 'a> {
        let known = all.iter().all(|v| !matches!(kind(v), Kind::Other));
        known.then(|| all.iter().map(|v| self.copy(v).expect("a known kind")))
    }

    pub(super) fn items(&self, all: &[Value]) -> Option<Items> {
        let items = Items::few(self.copies(all)?);
        mark(items.block().owners());
        Some(items)
    }

    pub(super) fn joined(&self, lists: &[&[Value]]) -> Option<Items> {
        self.grown(lists, 0)
    }

    fn grown(&self, lists: &[&[Value]], room: usize) -> Option<Items> {
        let parts = lists.iter().map(|list| self.copies(list));
        let parts = parts.collect::<Option<Vec<_>>>()?;
        let total = lists.iter().map(|list| list.len()).sum::<usize>();
        let mut all = Vec::with_capacity(total.max(room));
        parts.into_iter().for_each(|part| all.extend(part));
        let items = Items::from(all);
        mark(items.block().owners());
        Some(items)
    }

    /// A list with more items behind.
    pub(super) fn more(&self, list: &Items, more: &[Value]) -> Option<Items> {
        let owners = list.block().owners();
        if !mine(owners) || !list.fits(more.len()) {
            return self.grown(&[list, more], 2 * list.len());
        }
        let more = self.copies(more)?;
        self.more_owners(owners);
        // SAFETY: the owner that this adds has been counted.
        let mut longer = unsafe { std::ptr::read(list) };
        more.for_each(|v| longer.push(v));
        Some(longer)
    }

    pub(super) fn record(&self, names: &Names, all: &[Value]) -> Option<Value> {
        let values = self.copies(all)?;
        self.more_owners(owners(names));
        // SAFETY: the owner that this adds has been counted.
        let names = unsafe { std::ptr::read(names) };
        let fields = Fields::shaped(names, values);
        mark(fields.block().owners());
        Some(Value::Record(fields))
    }

    /// Mark a value that this thread made, but not its parts.
    pub(super) fn own(&self, v: &Value) {
        if let Kind::Counted(owners) = kind(v) {
            mark(owners);
        }
    }

    /// Mark a value of which this thread made every part.
    pub(super) fn adopt(&self, v: &Value) {
        walk(v, &mark);
    }

    /// Take the marks off a value, for the thread that gets it.
    pub(super) fn give(&self, v: &Value) {
        walk(v, &|owners| {
            // Other threads may look at the counts without a mark.
            let marked = mine(owners);
            if marked {
                owners.set(owners.get() & !OWN);
            }
            marked
        });
    }

    /// Drop a value.
    pub(super) fn release(&self, v: Value) {
        if matches!(kind(&v), Kind::Plain) {
            return drop(v);
        }
        let v = ManuallyDrop::new(v);
        if let Kind::Counted(owners) = kind(&v)
            && self.fewer_owners(owners)
        {
            crate::program::stack::roomy(|| self.dismantle(ManuallyDrop::into_inner(v)));
        }
    }

    /// Free a value without owners.
    fn dismantle(&self, v: Value) {
        // SAFETY: each part moves out of its block once, and the block has no
        // owner that could look at it.
        let empty = |values: &[Value]| {
            for v in values {
                self.release(unsafe { std::ptr::read(v) });
            }
        };
        match v {
            Value::String(text) => {
                if let Some(text) = text.shared() {
                    owners(text).set(1);
                }
            }
            Value::List(items) | Value::Tuple(items) => {
                let block = ManuallyDrop::new(items);
                let block = block.block();
                empty(block.first(block.used()));
                // SAFETY: see above. The head needs no drop.
                unsafe { std::ptr::read(block).hollow() };
            }
            Value::Record(fields) => {
                let fields = ManuallyDrop::new(fields);
                let block = fields.block();
                empty(block.first(block.used()));
                // SAFETY: see above. The names are the only part of the head
                // that needs a drop.
                unsafe {
                    let names = ManuallyDrop::new(std::ptr::read(fields.shared_names()));
                    if self.fewer_owners(owners(&names)) {
                        owners(&names).set(1);
                        drop(ManuallyDrop::into_inner(names));
                    }
                    std::ptr::read(block).hollow();
                }
            }
            _ => unreachable!("only these have counts"),
        }
    }

    /// Bring the counts up to date.
    ///
    /// # Safety
    /// No other thread runs, and all that this thread copied still has the
    /// owners that it had before.
    pub(super) unsafe fn settle(&self) {
        for (at, change) in self.0.take().places {
            if change != 0 {
                let owners = unsafe { &*(at as *const Owners) };
                owners.set(owners.get().wrapping_add_signed(change));
            }
        }
    }
}

/// Let `change` see the counts of a value and of all its parts, as long as it
/// says that a value is new to it.
fn walk(v: &Value, change: &impl Fn(&Owners) -> bool) {
    let Kind::Counted(count) = kind(v) else {
        return;
    };
    if !change(count) {
        return;
    }
    let parts = match v {
        Value::List(items) | Value::Tuple(items) => items.block().first(items.block().used()),
        Value::Record(fields) => {
            change(owners(fields.shared_names()));
            fields.block().first(fields.block().used())
        }
        _ => return,
    };
    crate::program::stack::roomy(|| parts.iter().for_each(|v| walk(v, change)));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Shared<'a>(&'a [Value], &'a Names, &'a Ledger);
    // SAFETY: the threads below only use these through their ledgers.
    unsafe impl Send for Shared<'_> {}
    struct Made(Vec<Value>);
    unsafe impl Send for Made {}

    fn next(seed: &mut usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed >> 8
    }

    /// Make values out of others at random, and keep some.
    fn work(Shared(old, names, ledger): Shared<'_>, mut seed: usize) -> Made {
        let copy = |v: &Value| ledger.copy(v).expect("a known kind");
        let mut all: Vec<Value> = old.iter().map(copy).collect();
        for _ in 0..4000 {
            let [a, b, to] = [(); 3].map(|()| next(&mut seed) % all.len());
            let item = &old[b % old.len()];
            let new = match next(&mut seed) % 8 {
                0 => ledger.record(names, &all[a.min(all.len() - 2)..][..2]),
                1 => ledger
                    .items(&all[a.min(b)..a.max(b).min(a.min(b) + 5)])
                    .map(Value::List),
                // A list that gets itself as an item would never go away.
                2 | 3 => match &all[a] {
                    Value::List(list) if list.len() < 50 => ledger
                        .more(list, std::slice::from_ref(item))
                        .map(Value::List),
                    v => ledger.copy(v),
                },
                4 => {
                    let text = Value::String(format!("text {a}").as_str().into());
                    let new = Value::List(vec![text.clone(), text].into());
                    ledger.adopt(&new);
                    Some(new)
                }
                5 => Some(Value::Integer(a as i64)),
                _ => ledger.copy(&old[a % old.len()]),
            };
            let new = new.expect("a known kind");
            // Nested values would grow without end.
            let new = if depth(&new) > 6 {
                ledger.release(new);
                Value::Null
            } else {
                new
            };
            ledger.release(std::mem::replace(&mut all[to], new));
        }
        let rest = all.split_off(all.len() / 2);
        rest.into_iter().for_each(|v| ledger.release(v));
        all.iter().for_each(|v| ledger.give(v));
        Made(all)
    }

    fn depth(v: &Value) -> usize {
        let deepest = |parts: &[Value]| 1 + parts.iter().map(depth).max().unwrap_or(0);
        match v {
            Value::List(items) => deepest(items),
            Value::Record(fields) => deepest(fields.values().as_slice()),
            _ => 0,
        }
    }

    /// All counts reachable from some values, in order.
    fn counts(all: &[Value]) -> Vec<usize> {
        let seen = RefCell::new(vec![]);
        for v in all {
            walk(v, &|owners| {
                seen.borrow_mut().push(owners.get());
                true
            });
        }
        seen.into_inner()
    }

    #[test]
    fn counts_are_right_after_all_threads() {
        let names: Names = Rc::new(vec!["a".into(), "b".into()]);
        let mut old = vec![];
        for i in 0..40 {
            let text = Value::String(format!("shared {i}").as_str().into());
            let list = Value::List(vec![text.clone(), Value::Integer(i)].into());
            let fields = [text.clone(), list.clone()].into_iter();
            old.extend([
                text,
                list,
                Value::Record(Fields::shaped(names.clone(), fields)),
            ]);
        }
        let before = (counts(&old), Rc::strong_count(&names));
        for round in 1..6 {
            let ledgers: Vec<_> = (0..4).map(|_| Ledger::default()).collect();
            let made: Vec<_> = std::thread::scope(|scope| {
                let start = |(i, ledger)| {
                    let shared = Shared(&old, &names, ledger);
                    scope.spawn(move || work({ shared }, round * 7919 + i))
                };
                let threads: Vec<_> = ledgers.iter().enumerate().map(start).collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });
            // SAFETY: all threads have ended, and `old` is as it was.
            ledgers.iter().for_each(|ledger| unsafe { ledger.settle() });
            for Made(all) in &made {
                assert!(counts(all).iter().all(|&n| n > 0 && n < 1 << 32));
            }
            assert_ne!(counts(&old), before.0);
            drop(made);
            assert_eq!((counts(&old), Rc::strong_count(&names)), before);
        }
    }
}
