//! Shared storage for lists, tuples, records and local names. Copying a value
//! copies one pointer. The first change to a shared one copies its elements.
use super::{Instance, Value};
use crate::Ground;
use std::{
    cell::{Cell, RefCell, UnsafeCell},
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    ptr::NonNull,
    rc::Rc,
};

/// The elements of a list or tuple.
///
/// Lists that grew out of one another share a buffer, and each sees its own
/// length of it. Appending to the longest fills spare room that no other list
/// can see, so building a list one element at a time takes linear time while
/// every earlier version stays as it was.
#[derive(Clone)]
pub struct Items {
    buffer: Rc<Buffer>,
    len: usize,
}

struct Buffer {
    // Invariant: elements below the vector's length are never written or
    // moved while the buffer is shared. `append` only adds past the end, and
    // only within the capacity.
    items: UnsafeCell<Vec<Value>>,
    // How many leading elements are known to hold no function or module.
    plain: Cell<usize>,
}

impl Items {
    fn append(&mut self, more: impl ExactSizeIterator<Item = Value>) {
        // Collect first: an iterator could itself read or extend this buffer.
        let more: Vec<_> = more.collect();
        let items = self.buffer.items.get();
        // SAFETY: a single thread owns the buffer (Rc), and no reference to
        // the vector itself outlives a method. The writes go to spare
        // capacity, which no slice handed out by `deref` covers.
        unsafe {
            let used = (*items).len();
            if used == self.len && (*items).capacity() - used >= more.len() {
                let end = (*items).as_mut_ptr().add(used);
                let n = more.len();
                for (i, v) in more.into_iter().enumerate() {
                    end.add(i).write(v);
                }
                (*items).set_len(used + n);
                self.len += n;
                return;
            }
        }
        let plain = self.buffer.plain.get().min(self.len);
        let mut grown = Vec::with_capacity((self.len + more.len()).max(2 * self.len));
        grown.extend_from_slice(self);
        grown.extend(more);
        *self = grown.into();
        self.buffer.plain.set(plain);
    }

    pub(super) fn push(&mut self, v: Value) {
        let items = self.buffer.items.get();
        // SAFETY: as in `append`.
        unsafe {
            if (*items).len() == self.len && (*items).capacity() > self.len {
                (*items).push(v);
                self.len += 1;
                return;
            }
        }
        self.append(std::iter::once(v));
    }

    pub fn as_slice(&self) -> &[Value] {
        self
    }

    /// This list followed by the others.
    pub(super) fn followed_by(mut self, rest: &[&Items]) -> Self {
        for part in rest {
            if self.is_empty() {
                self = (*part).clone();
            } else if !part.is_empty() {
                self.append(part.iter().cloned());
            }
        }
        self
    }
}
impl Default for Items {
    fn default() -> Self {
        Vec::new().into()
    }
}
impl Deref for Items {
    type Target = [Value];
    fn deref(&self) -> &[Value] {
        // SAFETY: the first `len` elements exist and stay in place for as
        // long as `self` keeps the buffer. See the invariant above.
        unsafe { std::slice::from_raw_parts((*self.buffer.items.get()).as_ptr(), self.len) }
    }
}
impl DerefMut for Items {
    fn deref_mut(&mut self) -> &mut [Value] {
        if Rc::get_mut(&mut self.buffer).is_none() {
            *self = self.to_vec().into();
        }
        let len = self.len;
        let buffer = Rc::get_mut(&mut self.buffer).unwrap();
        buffer.plain.set(0);
        &mut buffer.items.get_mut()[..len]
    }
}
impl From<Vec<Value>> for Items {
    fn from(items: Vec<Value>) -> Self {
        Self {
            len: items.len(),
            buffer: Rc::new(Buffer {
                items: UnsafeCell::new(items),
                plain: Cell::new(0),
            }),
        }
    }
}
impl From<Items> for Vec<Value> {
    fn from(items: Items) -> Self {
        let len = items.len;
        match Rc::try_unwrap(items.buffer) {
            Ok(mut buffer) => {
                let mut all = std::mem::take(buffer.items.get_mut());
                all.truncate(len);
                all
            }
            Err(buffer) => Items { buffer, len }.to_vec(),
        }
    }
}
impl FromIterator<Value> for Items {
    fn from_iter<T: IntoIterator<Item = Value>>(iter: T) -> Self {
        Vec::from_iter(iter).into()
    }
}
impl IntoIterator for Items {
    type Item = Value;
    type IntoIter = std::vec::IntoIter<Value>;
    fn into_iter(self) -> Self::IntoIter {
        Vec::from(self).into_iter()
    }
}
impl<'a> IntoIterator for &'a Items {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

type Names = Rc<Vec<String>>;
const RECENT: usize = 64;
thread_local! {
    // Records made at one place in a program repeat their names. Each slot
    // holds the last set of names with that hash.
    static NAMES: RefCell<Vec<Names>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn shared<T: AsRef<str>>(names: &[T]) -> Names {
    let hash = names.iter().fold(names.len(), |h, name| {
        name.as_ref()
            .bytes()
            .fold(h, |h, b| h.wrapping_mul(31).wrapping_add(b.into()))
    });
    NAMES.with_borrow_mut(|recent| {
        recent.resize_with(RECENT, Names::default);
        let slot = &mut recent[hash % RECENT];
        if !slot
            .iter()
            .map(|n| n.as_str())
            .eq(names.iter().map(|n| n.as_ref()))
        {
            *slot = Rc::new(names.iter().map(|n| n.as_ref().to_owned()).collect());
        }
        slot.clone()
    })
}

// A value may be nested more deeply than the stack can follow.
impl Drop for Buffer {
    fn drop(&mut self) {
        let items = self.items.get_mut();
        if !items.iter().all(simple) {
            let items = std::mem::take(items);
            super::stack::roomy(|| drop(items));
        }
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        if !self.values.iter().all(simple) {
            let values = std::mem::take(&mut self.values);
            super::stack::roomy(|| drop(values));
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

/// Where a field was in the last record. It holds that record's names, so no
/// other names can take their address.
#[derive(Default)]
pub(crate) struct Near {
    /// The address of `names`, to compare without a borrow.
    known: Cell<Option<NonNull<Vec<String>>>>,
    at: Cell<usize>,
    names: RefCell<Names>,
}

/// The fields of a record in name order. Records with the same names share
/// them, so a million rows do not repeat their column names.
#[derive(Clone, Default)]
pub struct Fields(Rc<Body>);

#[derive(Clone, Default)]
struct Body {
    names: Names,
    values: Vec<Value>,
    plain: Cell<bool>,
}

impl Body {
    fn new(names: Names, values: Vec<Value>) -> Self {
        Self {
            names,
            values,
            plain: Cell::new(false),
        }
    }
}

impl Fields {
    fn change(&mut self) -> &mut Body {
        let body = Rc::make_mut(&mut self.0);
        body.plain.set(false);
        body
    }
    fn find(&self, name: &str) -> std::result::Result<usize, usize> {
        self.0.names.binary_search_by(|n| n.as_str().cmp(name))
    }
    pub fn len(&self) -> usize {
        self.0.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.values.is_empty()
    }
    pub fn contains_key(&self, name: &str) -> bool {
        self.find(name).is_ok()
    }
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.find(name).ok().map(|i| &self.0.values[i])
    }
    /// A record whose names are sorted and differ.
    pub(super) fn shaped(names: Names, values: Vec<Value>) -> Self {
        debug_assert!(names.is_sorted_by(|a, b| a < b) && names.len() == values.len());
        Self(Rc::new(Body::new(names, values)))
    }
    /// A record of a few fields whose names differ.
    pub(crate) fn few<const N: usize>(mut fields: [(&str, Value); N]) -> Self {
        fields.sort_unstable_by_key(|f| f.0);
        let names = shared(&fields.each_ref().map(|f| f.0));
        Self::shaped(names, fields.into_iter().map(|f| f.1).collect())
    }
    /// A field that stands where the last record with these names had it.
    pub(crate) fn near(&self, name: &str, hint: &Near) -> Option<&Value> {
        let names = NonNull::from(&*self.0.names);
        if hint.known.get() == Some(names) {
            return self.0.values.get(hint.at.get());
        }
        let at = self.find(name).ok()?;
        *hint.names.borrow_mut() = self.0.names.clone();
        hint.known.set(Some(names));
        hint.at.set(at);
        Some(&self.0.values[at])
    }
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        let i = self.find(name).ok()?;
        Some(&mut self.change().values[i])
    }
    pub fn insert(&mut self, name: String, value: Value) -> Option<Value> {
        let at = self.find(&name);
        let body = self.change();
        match at {
            Ok(i) => Some(std::mem::replace(&mut body.values[i], value)),
            Err(i) => {
                Rc::make_mut(&mut body.names).insert(i, name);
                body.values.insert(i, value);
                None
            }
        }
    }
    pub fn remove(&mut self, name: &str) -> Option<Value> {
        let i = self.find(name).ok()?;
        let body = self.change();
        Rc::make_mut(&mut body.names).remove(i);
        Some(body.values.remove(i))
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&String, &mut Value) -> bool) {
        *self = std::mem::take(self)
            .into_iter()
            .filter_map(|(k, mut v)| keep(&k, &mut v).then_some((k, v)))
            .collect();
    }
    pub fn keys(&self) -> std::slice::Iter<'_, String> {
        self.0.names.iter()
    }
    pub fn values(&self) -> std::slice::Iter<'_, Value> {
        self.0.values.iter()
    }
    pub fn iter(
        &self,
    ) -> std::iter::Zip<std::slice::Iter<'_, String>, std::slice::Iter<'_, Value>> {
        self.keys().zip(self.values())
    }
}
impl From<BTreeMap<String, Value>> for Fields {
    fn from(fields: BTreeMap<String, Value>) -> Self {
        let (names, values): (Vec<_>, _) = fields.into_iter().unzip();
        let names = shared(&names);
        Self(Rc::new(Body::new(names, values)))
    }
}
impl From<Fields> for BTreeMap<String, Value> {
    fn from(fields: Fields) -> Self {
        fields.into_iter().collect()
    }
}
impl<const N: usize> From<[(String, Value); N]> for Fields {
    fn from(fields: [(String, Value); N]) -> Self {
        fields.into_iter().collect()
    }
}
impl FromIterator<(String, Value)> for Fields {
    fn from_iter<T: IntoIterator<Item = (String, Value)>>(iter: T) -> Self {
        let mut all: Vec<_> = iter.into_iter().collect();
        if all.is_sorted_by(|a, b| a.0 < b.0) {
            let (names, values): (Vec<_>, _) = all.into_iter().unzip();
            let names = shared(&names);
            return Self(Rc::new(Body::new(names, values)));
        }
        // The last value of a repeated name wins, as in an ordinary map.
        all.reverse();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all.dedup_by(|a, b| a.0 == b.0);
        all.into_iter().collect()
    }
}
impl IntoIterator for Fields {
    type Item = (String, Value);
    type IntoIter = std::iter::Zip<std::vec::IntoIter<String>, std::vec::IntoIter<Value>>;
    fn into_iter(self) -> Self::IntoIter {
        let mut body = Rc::unwrap_or_clone(self.0);
        Rc::unwrap_or_clone(std::mem::take(&mut body.names))
            .into_iter()
            .zip(std::mem::take(&mut body.values))
    }
}
impl<'a> IntoIterator for &'a Fields {
    type Item = (&'a String, &'a Value);
    type IntoIter = std::iter::Zip<std::slice::Iter<'a, String>, std::slice::Iter<'a, Value>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl std::ops::Index<&str> for Fields {
    type Output = Value;
    fn index(&self, name: &str) -> &Value {
        self.get(name).expect("missing record field")
    }
}

/// Names bound in one call. A call has few, so order beats a tree.
#[derive(Clone, Default)]
pub(super) struct Locals(Vec<(Rc<str>, Value)>);

impl Locals {
    fn find(&self, name: &str) -> std::result::Result<usize, usize> {
        self.0.binary_search_by(|(n, _)| n.as_ref().cmp(name))
    }
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.find(name).ok().map(|i| &self.0[i].1)
    }
    pub fn contains_key(&self, name: &str) -> bool {
        self.find(name).is_ok()
    }
    pub fn insert(&mut self, name: impl Into<Rc<str>> + AsRef<str>, value: Value) {
        match self.find(name.as_ref()) {
            Ok(i) => self.0[i].1 = value,
            Err(i) => self.0.insert(i, (name.into(), value)),
        }
    }
    pub fn names(&self) -> impl Iterator<Item = &Rc<str>> {
        self.0.iter().map(|(n, _)| n)
    }
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(_, v)| v)
    }
}

/// A sorted map. Versions share every part of the tree that did not change.
#[derive(Clone)]
pub struct Map {
    tree: Rc<rpds::RedBlackTreeMap<Ground, (Value, Value)>>,
    /// No value in it reaches a block instance.
    plain: Cell<bool>,
}

impl Default for Map {
    fn default() -> Self {
        Self {
            tree: Default::default(),
            plain: Cell::new(true),
        }
    }
}

impl Map {
    pub fn len(&self) -> usize {
        self.tree.size()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Ground, &(Value, Value))> {
        self.tree.iter()
    }
    /// The original keys and the values, in key order.
    pub fn values(&self) -> impl Iterator<Item = &(Value, Value)> {
        self.tree.values()
    }
    pub(super) fn get(&self, key: &Ground) -> Option<&(Value, Value)> {
        self.tree.get(key)
    }
    pub(super) fn with(&self, key: Ground, original: &Value, value: &Value) -> Self {
        let mut found = Vec::new();
        let plain = self.plain.get() && value.reach(&mut found).is_some() && found.is_empty();
        Self {
            tree: Rc::new(self.tree.insert(key, (original.clone(), value.clone()))),
            plain: Cell::new(plain),
        }
    }
    pub(super) fn without(&self, key: &Ground) -> Self {
        Self {
            tree: Rc::new(self.tree.remove(key)),
            plain: self.plain.clone(),
        }
    }
}

/// Block instances that a value can still reach. `None` when it holds
/// something this walk does not know, so the caller must keep everything.
pub(super) type Reach = Option<()>;

fn all<'a>(
    values: impl IntoIterator<Item = &'a Value>,
    plain: &Cell<bool>,
    out: &mut Vec<Instance>,
) -> Reach {
    if plain.get() {
        return Some(());
    }
    let before = out.len();
    for v in values {
        v.reach(out)?;
    }
    plain.set(out.len() == before);
    Some(())
}

impl super::Env {
    pub(super) fn reach(&self, out: &mut Vec<Instance>) -> Reach {
        out.push(self.instance);
        for v in self.locals.values().chain(&self.slots) {
            v.reach(out)?;
        }
        Some(())
    }
}

impl Value {
    pub(super) fn reach(&self, out: &mut Vec<Instance>) -> Reach {
        super::stack::roomy(|| self.inner_reach(out))
    }

    fn inner_reach(&self, out: &mut Vec<Instance>) -> Reach {
        match self {
            Self::Function(i, _) | Self::Module(i) | Self::ResourceRoot(i, _) => out.push(*i),
            Self::Partial(p) => p.frame.reach(out)?,
            Self::Remembered(memo) => memo.function.reach(out)?,
            Self::List(xs) | Self::Tuple(xs) => {
                let plain = &xs.buffer.plain;
                for (i, v) in xs.iter().enumerate().skip(plain.get()) {
                    let before = out.len();
                    v.reach(out)?;
                    if out.len() == before && plain.get() == i {
                        plain.set(i + 1);
                    }
                }
            }
            Self::Record(r) => all(r.values(), &r.0.plain, out)?,
            Self::Map(m) => all(m.values().map(|(_, v)| v), &m.plain, out)?,
            Self::Gradient(v) | Self::Jacobian(v) | Self::Projection(v, _) => v.reach(out)?,
            Self::Single(one) => one.value.reach(out)?,
            Self::Calculation { subject, .. } => subject.reach(out)?,
            Self::Mapped(_, vs) | Self::Distribution(vs) => {
                for v in vs.iter() {
                    v.reach(out)?;
                }
            }
            Self::Namespace(vs) => {
                for v in vs.iter() {
                    v.reach(out)?;
                }
            }
            Self::Iri(_)
            | Self::Term(_)
            | Self::Vocabulary(_)
            | Self::String(_)
            | Self::Bytes(_)
            | Self::Dense(_)
            | Self::Stream(_)
            | Self::Integer(_)
            | Self::Axis(_)
            | Self::Keyed(_)
            | Self::Tensor(_)
            | Self::Float(_)
            | Self::Unary(_)
            | Self::Exact(_)
            | Self::Residual(_)
            | Self::Bool(_)
            | Self::Null
            | Self::Native(_)
            | Self::Graph(_)
            | Self::Snapshot(_)
            | Self::Pattern(_)
            | Self::Rows(_)
            | Self::Type(_)
            | Self::Check(_) => (),
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(xs: &Items) -> Vec<i64> {
        let int = |v: &Value| match v {
            Value::Integer(n) => *n,
            _ => unreachable!(),
        };
        xs.iter().map(int).collect()
    }
    fn list(xs: impl IntoIterator<Item = i64>) -> Items {
        xs.into_iter().map(Value::Integer).collect()
    }

    #[test]
    fn versions_of_a_growing_list_stay_independent() {
        let mut versions = vec![list([])];
        for i in 0..200 {
            let next = versions[i as usize].clone().followed_by(&[&list([i])]);
            versions.push(next);
        }
        for (n, xs) in versions.iter().enumerate() {
            assert_eq!(ints(xs), (0..n as i64).collect::<Vec<_>>());
        }
        // Two different continuations of one version cannot share its end.
        let base = versions[150].clone();
        let (a, b) = (
            base.clone().followed_by(&[&list([-1, -2])]),
            base.clone().followed_by(&[&list([-3])]),
        );
        assert_eq!(ints(&a)[149..], [149, -1, -2]);
        assert_eq!(ints(&b)[149..], [149, -3]);
        assert_eq!(ints(&versions[200])[150], 150);
    }

    #[test]
    fn a_list_can_follow_itself_and_changes_stay_private() {
        let xs = list(0..3);
        let mut twice = xs.clone().followed_by(&[&xs, &xs]);
        assert_eq!(ints(&twice), [0, 1, 2, 0, 1, 2, 0, 1, 2]);
        let kept = twice.clone();
        twice[0] = Value::Integer(9);
        assert_eq!((ints(&kept)[0], ints(&twice)[0]), (0, 9));
        // A shorter version drops what only a longer one could see.
        let mut short = list(0..2);
        drop(short.clone().followed_by(&[&list([5])]));
        short[1] = Value::Integer(7);
        assert_eq!(ints(&short), [0, 7]);
        assert_eq!(Vec::from(short).len(), 2);
    }
}

/// Where machine code finds the parts of a list or a record, in bytes. The
/// compiler may order the fields of a struct as it likes, so these are measured.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy)]
pub(super) struct Offsets {
    /// In a list: the pointer to its buffer, and its length.
    pub buffer: i32,
    pub len: i32,
    /// From a buffer: the pointer to its first element.
    pub elements: i32,
    /// From the body of a record: its names, and the pointer to its values.
    pub names: i32,
    pub fields: i32,
}

#[cfg(not(target_family = "wasm"))]
impl Offsets {
    /// `None` if this build does not lay values out in a way that is known.
    pub(super) fn measure() -> Option<Self> {
        use std::mem::offset_of;
        let items: Items = vec![Value::Null, Value::Null].into();
        let buffer = shared_at(&items.buffer)?;
        let vector = vector_at(&[Value::Null, Value::Null])?;
        let body = Rc::new(Body::new(Names::default(), vec![Value::Null]));
        let inside = shared_at(&body)?;
        let offset = |n: usize| i32::try_from(n).ok();
        Some(Self {
            buffer: offset(offset_of!(Items, buffer))?,
            len: offset(offset_of!(Items, len))?,
            elements: offset(buffer + offset_of!(Buffer, items) + vector)?,
            names: offset(inside + offset_of!(Body, names))?,
            fields: offset(inside + offset_of!(Body, values) + vector)?,
        })
    }
}

/// The address that a shared pointer holds.
#[cfg(not(target_family = "wasm"))]
pub(super) fn address<T>(shared: &Rc<T>) -> usize {
    const { assert!(size_of::<Rc<T>>() == size_of::<usize>()) };
    // SAFETY: a pointer to a sized value is one word, checked above.
    unsafe { std::mem::transmute_copy::<Rc<T>, usize>(shared) }
}

/// From the address in a shared pointer to the value, if the count of owners
/// comes first there.
#[cfg(not(target_family = "wasm"))]
pub(super) fn shared_at<T>(shared: &Rc<T>) -> Option<usize> {
    let start = address(shared);
    let count = || {
        // SAFETY: the allocation of a shared value starts here, and its counts
        // are whole words.
        unsafe { std::ptr::read(start as *const usize) }
    };
    let before = count();
    let more = shared.clone();
    let counts = before == Rc::strong_count(shared) - 1 && count() == before + 1;
    drop(more);
    (counts && count() == before).then(|| Rc::as_ptr(shared) as usize - start)
}

/// Where a vector holds the address of its elements.
#[cfg(not(target_family = "wasm"))]
pub(super) fn vector_at<T: Clone>(sample: &[T]) -> Option<usize> {
    let vector = sample.to_vec();
    const { assert!(size_of::<Vec<T>>() == 3 * size_of::<usize>()) };
    // SAFETY: a vector is three words, checked above, all of them initialized.
    let words = unsafe { std::mem::transmute_copy::<Vec<T>, [usize; 3]>(&vector) };
    let at = words.iter().position(|w| *w == vector.as_ptr() as usize)?;
    Some(at * size_of::<usize>())
}

#[cfg(not(target_family = "wasm"))]
impl Near {
    pub(super) fn known(&self) -> Option<(Names, usize)> {
        self.known.get()?;
        Some((self.names.borrow().clone(), self.at.get()))
    }
}
