//! A sorted map whose versions share all nodes that are the same. A change
//! copies the nodes on the way to its place, or changes them where they are if
//! no other version has them.
use std::rc::Rc;

/// The most entries of a node. Half of them stay when one is split.
const MOST: usize = 16;

#[derive(Clone)]
pub(super) struct Tree<K, V>(Rc<Node<K, V>>);

enum Node<K, V> {
    Leaf(Vec<(K, V)>),
    /// The parts, each with a key that is not above its own ones and above all
    /// of the part before it. The first one needs none, so it can be anything.
    Inner(Vec<(K, Tree<K, V>)>),
}

/// A copy has room for another entry.
fn copy<T: Clone>(all: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(MOST + 1);
    out.extend_from_slice(all);
    out
}

impl<K: Clone, V: Clone> Clone for Node<K, V> {
    fn clone(&self) -> Self {
        match self {
            Self::Leaf(all) => Self::Leaf(copy(all)),
            Self::Inner(all) => Self::Inner(copy(all)),
        }
    }
}

impl<K, V> Default for Tree<K, V> {
    fn default() -> Self {
        Self(Rc::new(Node::Leaf(vec![])))
    }
}

/// The part that has the place of a key.
fn part<K: Ord, T>(parts: &[(K, T)], key: &K) -> usize {
    parts[1..].partition_point(|(k, _)| k <= key)
}

fn halve<T>(all: &mut Vec<T>) -> Option<Vec<T>> {
    if all.len() <= MOST {
        return None;
    }
    let mut right = Vec::with_capacity(MOST + 1);
    right.extend(all.drain(all.len() / 2..));
    Some(right)
}

impl<K: Ord + Clone, V: Clone> Tree<K, V> {
    pub fn get(&self, key: &K) -> Option<&V> {
        let mut node = self;
        loop {
            match &*node.0 {
                Node::Leaf(all) => {
                    let i = all.binary_search_by(|(k, _)| k.cmp(key)).ok()?;
                    return Some(&all[i].1);
                }
                Node::Inner(parts) => node = &parts[part(parts, key)].1,
            }
        }
    }

    /// Set the value of a key. Says whether the key is new.
    pub fn insert(&mut self, key: K, value: V) -> bool {
        let (new, right) = self.put(key, value);
        if let Some((key, right)) = right {
            let mut parts = Vec::with_capacity(MOST + 1);
            parts.extend([(key.clone(), self.clone()), (key, right)]);
            self.0 = Rc::new(Node::Inner(parts));
        }
        new
    }

    /// The same, with the right half of a node that got too large.
    fn put(&mut self, key: K, value: V) -> (bool, Option<(K, Self)>) {
        match Rc::make_mut(&mut self.0) {
            Node::Leaf(all) => match all.binary_search_by(|(k, _)| k.cmp(&key)) {
                Ok(i) => {
                    all[i] = (key, value);
                    (false, None)
                }
                Err(i) => {
                    all.insert(i, (key, value));
                    let right = halve(all).map(|r| (r[0].0.clone(), Self(Rc::new(Node::Leaf(r)))));
                    (true, right)
                }
            },
            Node::Inner(parts) => {
                let i = part(parts, &key);
                let (new, right) = parts[i].1.put(key, value);
                if let Some(right) = right {
                    parts.insert(i + 1, right);
                }
                let right = halve(parts).map(|r| (r[0].0.clone(), Self(Rc::new(Node::Inner(r)))));
                (new, right)
            }
        }
    }

    /// Take a key away, if it is there. Nodes only go when they are empty, so
    /// the tree is never deeper than it was at its largest.
    pub fn remove(&mut self, key: &K) -> bool {
        if self.get(key).is_none() {
            return false;
        }
        self.take(key);
        while let Node::Inner(parts) = &*self.0
            && let [(_, only)] = &parts[..]
        {
            *self = only.clone();
        }
        true
    }

    /// Says whether the node is empty now.
    fn take(&mut self, key: &K) -> bool {
        match Rc::make_mut(&mut self.0) {
            Node::Leaf(all) => {
                if let Ok(i) = all.binary_search_by(|(k, _)| k.cmp(key)) {
                    all.remove(i);
                }
                all.is_empty()
            }
            Node::Inner(parts) => {
                let i = part(parts, key);
                if parts[i].1.take(key) {
                    parts.remove(i);
                }
                parts.is_empty()
            }
        }
    }
}

impl<K, V> Tree<K, V> {
    /// All entries in the order of their keys.
    pub fn iter(&self) -> Iter<'_, K, V> {
        let mut iter = Iter {
            leaf: [].iter(),
            above: vec![],
        };
        iter.enter(self);
        iter
    }
}

pub(super) struct Iter<'a, K, V> {
    leaf: std::slice::Iter<'a, (K, V)>,
    /// What is left of the nodes on the way to the leaf.
    above: Vec<std::slice::Iter<'a, (K, Tree<K, V>)>>,
}

impl<'a, K, V> Iter<'a, K, V> {
    fn enter(&mut self, mut tree: &'a Tree<K, V>) {
        loop {
            match &*tree.0 {
                Node::Leaf(all) => {
                    self.leaf = all.iter();
                    return;
                }
                Node::Inner(parts) => {
                    let mut parts = parts.iter();
                    let Some((_, first)) = parts.next() else {
                        return;
                    };
                    self.above.push(parts);
                    tree = first;
                }
            }
        }
    }
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((k, v)) = self.leaf.next() {
                return Some((k, v));
            }
            match self.above.last_mut()?.next() {
                Some((_, tree)) => self.enter(tree),
                None => {
                    self.above.pop();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Change a tree and a map of the standard library in the same way at
    /// random, keep old versions, and compare all in the end.
    #[test]
    fn versions_stay_as_they_were() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) % n
        };
        let same = |tree: &Tree<u64, u64>, map: &BTreeMap<u64, u64>| {
            assert!(tree.iter().eq(map.iter()));
        };
        for keys in [5, 40, 3000] {
            let mut versions = vec![(Tree::default(), BTreeMap::new())];
            for step in 0..20_000 {
                // Long times of growing and of shrinking.
                let shrinks = step / 2500 % 2 == 1;
                let (key, value) = (next(keys), next(1000));
                let last = versions.len() - 1;
                if next(50) == 0 {
                    let old = versions[next(last as u64 + 1) as usize].clone();
                    versions.push(old);
                    if versions.len() > 40 {
                        let (tree, map) = versions.swap_remove(next(40) as usize);
                        same(&tree, &map);
                    }
                    continue;
                }
                let (tree, map) = &mut versions[last];
                assert_eq!(tree.get(&key), map.get(&key));
                if next(10) < if shrinks { 8 } else { 2 } {
                    assert_eq!(tree.remove(&key), map.remove(&key).is_some());
                } else {
                    assert_eq!(tree.insert(key, value), map.insert(key, value).is_none());
                }
            }
            for (tree, map) in &versions {
                same(tree, map);
                for key in 0..keys {
                    assert_eq!(tree.get(&key), map.get(&key));
                }
            }
        }
    }
}
