//! Shared values in one allocation with their count of owners. A record or a
//! short list needs one block of memory this way, where a shared vector needs
//! two.
use super::Value;
use std::{
    alloc::{Layout, alloc, dealloc, handle_alloc_error},
    cell::Cell,
    marker::PhantomData,
    mem::ManuallyDrop,
    ptr::NonNull,
};

/// A head and its values, which copies of the block share.
///
/// Values are only added, never moved or written, while the block has several
/// owners. So a slice of the values stays valid while others add more.
pub(super) struct Block<H> {
    at: NonNull<Inner<H>>,
    owns: PhantomData<(Inner<H>, Value)>,
}

/// The values stand behind this, or in the memory of the vector they came in.
#[repr(C)]
struct Inner<H> {
    // Machine code counts new owners in the first word, as in an `Rc`.
    owners: Cell<usize>,
    values: *mut Value,
    used: Cell<usize>,
    room: usize,
    head: H,
}

impl<H> Block<H> {
    /// Where machine code finds the address of the values and the head.
    pub const VALUES: usize = std::mem::offset_of!(Inner<H>, values);
    pub const HEAD: usize = std::mem::offset_of!(Inner<H>, head);

    fn layout(room: usize) -> (Layout, usize) {
        let values = Layout::array::<Value>(room).expect("room for the values");
        let (layout, at) = Layout::new::<Inner<H>>()
            .extend(values)
            .expect("room for the values");
        (layout.pad_to_align(), at)
    }

    fn start(head: H, inside: usize, outside: Option<(*mut Value, usize, usize)>) -> Self {
        let (layout, behind) = Self::layout(inside);
        // SAFETY: the layout has the size of `Inner` at least.
        let start = unsafe { alloc(layout) };
        let Some(at) = NonNull::new(start.cast::<Inner<H>>()) else {
            handle_alloc_error(layout)
        };
        // SAFETY: `behind` is within the allocation, or at its end if no value
        // has room there.
        let (values, used, room) =
            outside.unwrap_or_else(|| (unsafe { start.add(behind) }.cast(), 0, inside));
        let inner = Inner {
            owners: Cell::new(1),
            values,
            used: Cell::new(used),
            room,
            head,
        };
        // SAFETY: the allocation is new, and aligned for `Inner`.
        unsafe { at.write(inner) };
        Self {
            at,
            owns: PhantomData,
        }
    }

    /// A block without values yet.
    pub fn with_room(head: H, room: usize) -> Self {
        Self::start(head, room, None)
    }

    pub fn of(head: H, values: impl ExactSizeIterator<Item = Value>) -> Self {
        let count = values.len();
        let block = Self::with_room(head, count);
        let places = block.inner().values;
        let mut at = 0;
        // A loop inside the iterator can make each value where it stays. One
        // that is made elsewhere in parts first is slow to copy at once.
        values.for_each(|value| {
            assert!(at < count, "the iterator knows its length");
            // SAFETY: the place is within the room, and nothing is there yet.
            unsafe { places.add(at).write(value) };
            at += 1;
        });
        block.inner().used.set(at);
        block
    }

    /// Room for `count` values and the values that `next` gives for it, unless
    /// it gives none.
    #[inline]
    pub fn filled(
        head: H,
        count: usize,
        mut next: impl FnMut(usize) -> Option<Value>,
    ) -> Option<Self> {
        let block = Self::with_room(head, count);
        let values = block.inner().values;
        // The count follows at the end, so that the places can be written
        // without waiting for each other.
        for i in 0..count {
            let Some(value) = next(i) else {
                block.inner().used.set(i);
                return None;
            };
            // SAFETY: the place is within the room, and nothing is there yet.
            unsafe { values.add(i).write(value) };
        }
        block.inner().used.set(count);
        Some(block)
    }

    /// Take over the memory of a vector.
    pub fn from_vec(head: H, values: Vec<Value>) -> Self {
        let mut values = ManuallyDrop::new(values);
        let parts = (values.as_mut_ptr(), values.len(), values.capacity());
        Self::start(head, 0, Some(parts))
    }

    fn inner(&self) -> &Inner<H> {
        // SAFETY: the allocation lives as long as it has an owner.
        unsafe { self.at.as_ref() }
    }

    pub fn head(&self) -> &H {
        &self.inner().head
    }

    pub fn used(&self) -> usize {
        self.inner().used.get()
    }

    pub fn room(&self) -> usize {
        self.inner().room
    }

    /// Add a value where there is room, which no slice of the others covers.
    pub fn push(&self, value: Value) {
        let used = self.used();
        assert!(used < self.room(), "a block has room for its values");
        // SAFETY: the place is within the room, and nothing is there yet.
        unsafe { self.inner().values.add(used).write(value) };
        self.inner().used.set(used + 1);
    }

    /// The first `len` values.
    pub fn first(&self, len: usize) -> &[Value] {
        debug_assert!(len <= self.used());
        // SAFETY: callers ask for values that exist. They stay in place, see
        // above.
        unsafe { std::slice::from_raw_parts(self.inner().values, len) }
    }

    /// The count of owners.
    pub fn owners(&self) -> &Cell<usize> {
        &self.inner().owners
    }

    /// Free the block, but drop neither its values nor its head.
    ///
    /// # Safety
    /// Nothing may use the block afterwards. The caller took the head and the
    /// values out.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    pub unsafe fn hollow(self) {
        let block = ManuallyDrop::new(self);
        // SAFETY: the caller's promise.
        unsafe { block.free() }
    }

    /// Give the memory back.
    ///
    /// # Safety
    /// The values and the head are gone, and nothing uses the block again.
    unsafe fn free(&self) {
        let inside = self.inside();
        let (values, room) = (self.inner().values, self.room());
        // SAFETY: what is left is the memory of a vector that `from_vec` took
        // over and the block itself, each with the layout it was allocated
        // with.
        unsafe {
            if !inside {
                drop(Vec::from_raw_parts(values, 0, room));
            }
            let layout = Self::layout(if inside { room } else { 0 }).0;
            dealloc(self.at.as_ptr().cast(), layout);
        }
    }

    pub fn alone(&self) -> bool {
        self.inner().owners.get() == 1
    }

    /// The head and all values, unless another owner sees them.
    pub fn parts(&mut self) -> Option<(&mut H, &mut [Value])> {
        if !self.alone() {
            return None;
        }
        // SAFETY: this is the only owner, and it is borrowed.
        unsafe {
            let inner = self.at.as_mut();
            let values = std::slice::from_raw_parts_mut(inner.values, inner.used.get());
            Some((&mut inner.head, values))
        }
    }

    /// Whether the values are behind the head.
    fn inside(&self) -> bool {
        let behind = Self::layout(0).1;
        self.at.as_ptr().cast::<u8>().wrapping_add(behind) == self.inner().values.cast()
    }

    /// The vector that the values are in, which leaves the block without any.
    /// Only a single owner may call this.
    fn take(&mut self) -> Vec<Value> {
        let inside = self.inside();
        // SAFETY: only one owner is left. The values move out once, since none
        // are counted afterwards.
        unsafe {
            let inner = self.at.as_mut();
            let used = inner.used.replace(0);
            if !inside {
                let room = std::mem::replace(&mut inner.room, 0);
                return Vec::from_raw_parts(inner.values, used, room);
            }
            let mut values = Vec::with_capacity(used);
            std::ptr::copy_nonoverlapping(inner.values, values.as_mut_ptr(), used);
            values.set_len(used);
            values
        }
    }

    /// All values, moved out if nobody else has them.
    pub fn into_vec(mut self, len: usize) -> Vec<Value> {
        if !self.alone() {
            return self.first(len).to_vec();
        }
        let mut values = self.take();
        values.truncate(len);
        values
    }
}

impl<H> Clone for Block<H> {
    fn clone(&self) -> Self {
        let owners = &self.inner().owners;
        owners.set(owners.get().checked_add(1).expect("countable owners"));
        Self {
            at: self.at,
            owns: PhantomData,
        }
    }
}

// A value may be nested more deeply than the stack can follow.
impl<H> Drop for Block<H> {
    fn drop(&mut self) {
        let owners = &self.inner().owners;
        owners.set(owners.get() - 1);
        if owners.get() != 0 {
            return;
        }
        let values = self.inner().values;
        let used = self.used();
        if !self.first(used).iter().all(simple) {
            let values = std::ptr::slice_from_raw_parts_mut(values, used);
            // SAFETY: the last owner is gone, so nothing else sees them.
            super::stack::roomy(|| unsafe { std::ptr::drop_in_place(values) });
        } else {
            // SAFETY: as above.
            unsafe {
                std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(values, used));
            }
        }
        // SAFETY: the values are gone, and the head goes now.
        unsafe {
            std::ptr::drop_in_place(&raw mut (*self.at.as_ptr()).head);
            self.free();
        }
    }
}

/// Whether a value has no others inside.
fn simple(v: &Value) -> bool {
    matches!(
        v,
        Value::Null | Value::Bool(_) | Value::Integer(_) | Value::Float(_) | Value::String(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxrdf::NamedNode;
    use std::sync::Arc;

    /// Values that count their owners, nested to different depths.
    fn sample(n: usize, term: &Arc<NamedNode>) -> Vec<Value> {
        let deep = |i| match i % 3 {
            0 => Value::Integer(i as i64),
            1 => Value::Iri(term.clone()),
            _ => Value::List(vec![Value::Iri(term.clone()); i].into()),
        };
        (0..n).map(deep).collect()
    }

    #[test]
    fn every_value_is_dropped_once() {
        let term = Arc::new(NamedNode::new_unchecked("urn:counted"));
        let head = term.clone();
        for n in [0, 1, 2, 5, 40] {
            for outside in [false, true] {
                let make = || {
                    let values = sample(n, &term);
                    if outside {
                        Block::from_vec(head.clone(), values)
                    } else {
                        Block::of(head.clone(), values.into_iter())
                    }
                };
                drop(make());
                let block = make();
                let other = block.clone();
                assert!(!block.alone() && other.used() == n);
                assert_eq!(block.into_vec(n / 2).len(), n / 2);
                assert!(other.alone() && other.first(n).len() == n);
                assert_eq!(other.into_vec(n).len(), n);
                let mut short = make();
                assert!(short.parts().is_some_and(|(_, values)| values.len() == n));
                assert_eq!(short.into_vec(n / 2).len(), n / 2);
                let partly = Block::with_room(head.clone(), n + 3);
                sample(n, &term).into_iter().for_each(|v| partly.push(v));
                let slice = partly.first(n);
                partly.push(Value::Null);
                assert_eq!(slice.len(), n);
            }
        }
        drop(head);
        assert_eq!(Arc::strong_count(&term), 1);
    }
}
