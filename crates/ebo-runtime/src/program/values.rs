//! Shared storage for lists, tuples, records and local names. Copying a value
//! copies one pointer. The first change to a shared one copies its elements.
use super::Value;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    rc::Rc,
};

/// The elements of a list or tuple.
#[derive(Clone, Default)]
pub struct Items(Rc<Vec<Value>>);

impl Deref for Items {
    type Target = Vec<Value>;
    fn deref(&self) -> &Vec<Value> {
        &self.0
    }
}
impl DerefMut for Items {
    fn deref_mut(&mut self) -> &mut Vec<Value> {
        Rc::make_mut(&mut self.0)
    }
}
impl From<Vec<Value>> for Items {
    fn from(items: Vec<Value>) -> Self {
        Self(Rc::new(items))
    }
}
impl From<Items> for Vec<Value> {
    fn from(items: Items) -> Self {
        Rc::unwrap_or_clone(items.0)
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
        self.0.iter()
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
}

impl Fields {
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
        Some(&mut Rc::make_mut(&mut self.0).values[i])
    }
    pub fn insert(&mut self, name: String, value: Value) -> Option<Value> {
        let at = self.find(&name);
        let body = Rc::make_mut(&mut self.0);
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
        let body = Rc::make_mut(&mut self.0);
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
    /// The same names with other values, given in name order.
    pub(crate) fn with(&self, values: Vec<Value>) -> Self {
        assert_eq!(values.len(), self.len());
        let names = self.0.names.clone();
        Self(Rc::new(Body { names, values }))
    }
}
impl From<BTreeMap<String, Value>> for Fields {
    fn from(fields: BTreeMap<String, Value>) -> Self {
        let (names, values): (Vec<_>, _) = fields.into_iter().unzip();
        let names = shared(names);
        Self(Rc::new(Body { names, values }))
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
            return Self(Rc::new(Body { names, values }));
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
