//! Shared storage for lists, tuples, records and local names. Copying a value
//! copies one pointer. The first change to a shared one copies its elements.
use super::{Instance, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    rc::Rc,
};

/// The elements of a list or tuple.
#[derive(Clone, Default)]
pub struct Items(Rc<Shared>);

#[derive(Clone, Default)]
struct Shared {
    items: Vec<Value>,
    // Known to hold no function or module. Unset again by any change.
    plain: Cell<bool>,
}

impl Deref for Items {
    type Target = Vec<Value>;
    fn deref(&self) -> &Vec<Value> {
        &self.0.items
    }
}
impl DerefMut for Items {
    fn deref_mut(&mut self) -> &mut Vec<Value> {
        let shared = Rc::make_mut(&mut self.0);
        shared.plain.set(false);
        &mut shared.items
    }
}
impl From<Vec<Value>> for Items {
    fn from(items: Vec<Value>) -> Self {
        Self(Rc::new(Shared {
            items,
            plain: Cell::new(false),
        }))
    }
}
impl From<Items> for Vec<Value> {
    fn from(items: Items) -> Self {
        Rc::unwrap_or_clone(items.0).items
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
        self.0.items.iter()
    }
}

type Names = Rc<Vec<String>>;
const RECENT: usize = 64;
thread_local! {
    // Records made at one place in a program repeat their names. Each slot
    // holds the last set of names with that hash.
    static NAMES: RefCell<Vec<Names>> = const { RefCell::new(Vec::new()) };
}

fn shared(names: Vec<String>) -> Names {
    let hash = names.iter().fold(names.len(), |h, name| {
        name.bytes()
            .fold(h, |h, b| h.wrapping_mul(31).wrapping_add(b.into()))
    });
    NAMES.with_borrow_mut(|recent| {
        recent.resize_with(RECENT, Names::default);
        let slot = &mut recent[hash % RECENT];
        if **slot != names {
            *slot = Rc::new(names);
        }
        slot.clone()
    })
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
        let names = shared(names);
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
            let names = shared(names);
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
        let body = Rc::unwrap_or_clone(self.0);
        Rc::unwrap_or_clone(body.names).into_iter().zip(body.values)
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
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(_, v)| v)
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
        match self {
            Self::Function(i, _) | Self::Module(i) | Self::ResourceRoot(i, _) => out.push(*i),
            Self::Partial(p) => p.frame.reach(out)?,
            Self::Lambda(l) => l.frame.reach(out)?,
            Self::List(xs) | Self::Tuple(xs) => all(xs, &xs.0.plain, out)?,
            Self::Record(r) => all(r.values(), &r.0.plain, out)?,
            Self::Map(m) => {
                for (_, v) in m.values() {
                    v.reach(out)?;
                }
            }
            Self::Gradient(v) | Self::Jacobian(v) | Self::Projection(v, _) => v.reach(out)?,
            Self::Single { value, .. } => value.reach(out)?,
            Self::Calculation { subject, .. } => subject.reach(out)?,
            Self::Mapped(_, vs) | Self::Distribution(vs) => {
                for v in vs.iter() {
                    v.reach(out)?;
                }
            }
            Self::Namespace(vs) => {
                for v in vs {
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
