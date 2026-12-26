//! Stable edge numbers and dense fact positions for a revised view.
//! Keep the original rows implicit. Only holes and live additions take space.
use super::Triple;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct Order {
    shared: usize,
    next: usize,
    holes: Option<Arc<Tree<()>>>,
    added: Option<Arc<Tree<Triple>>>,
}

impl Order {
    pub(crate) fn new(shared: usize) -> Self {
        Self {
            shared,
            next: shared,
            holes: None,
            added: None,
        }
    }

    fn kept(&self) -> usize {
        self.shared - self.holes.as_ref().map_or(0, |t| t.size())
    }

    pub(crate) fn len(&self) -> usize {
        self.kept() + self.added.as_ref().map_or(0, |t| t.size())
    }

    pub(crate) fn remove(&mut self, entry: u32) {
        if (entry as usize) < self.shared {
            self.holes = Some(Tree::insert(self.holes.as_ref(), entry, ()));
        } else {
            self.added = self.added.as_ref().expect("appended row").without(entry);
        }
    }

    pub(crate) fn append(&mut self, row: Triple) -> Option<u32> {
        let entry = u32::try_from(self.next).ok()?;
        self.next = self.next.checked_add(1)?;
        self.added = Some(Tree::insert(self.added.as_ref(), entry, row));
        Some(entry)
    }

    pub(crate) fn number(&self, entry: u32) -> u32 {
        if (entry as usize) < self.shared {
            entry - self.holes.as_ref().map_or(0, |t| t.before(entry)) as u32
        } else {
            (self.kept() + self.added.as_ref().expect("appended row").before(entry)) as u32
        }
    }

    pub(crate) fn get<'a>(&'a self, shared: &'a [Triple], id: usize) -> &'a Triple {
        let kept = self.kept();
        if id >= kept {
            return self.added.as_ref().expect("appended row").at(id - kept);
        }
        let entry = self.holes.as_ref().map_or(id, |t| t.skip_holes(id));
        &shared[entry]
    }
}

/// A compressed binary trie. Each fork splits at the highest differing bit
/// of its keys. Paths are at most 32 forks, including for sorted insertions.
#[derive(Debug)]
enum Tree<T> {
    Leaf(u32, T),
    Fork {
        cut: u32,
        size: usize,
        left: Arc<Self>,
        right: Arc<Self>,
    },
}

impl<T> Tree<T> {
    fn size(&self) -> usize {
        match self {
            Self::Leaf(..) => 1,
            Self::Fork { size, .. } => *size,
        }
    }

    fn fork(cut: u32, left: Arc<Self>, right: Arc<Self>) -> Arc<Self> {
        Arc::new(Self::Fork {
            cut,
            size: left.size() + right.size(),
            left,
            right,
        })
    }

    fn insert(root: Option<&Arc<Self>>, entry: u32, value: T) -> Arc<Self> {
        let Some(root) = root else {
            return Arc::new(Self::Leaf(entry, value));
        };
        let prefix = match **root {
            Self::Leaf(key, _) => key,
            Self::Fork {
                cut,
                ref left,
                ref right,
                ..
            } => {
                // The lowest set bit of cut is the fork's branching bit.
                // A key with the same higher bits belongs under this fork.
                if entry == cut || (entry ^ cut).ilog2() <= cut.trailing_zeros() {
                    return if entry < cut {
                        Self::fork(cut, Self::insert(Some(left), entry, value), right.clone())
                    } else {
                        Self::fork(cut, left.clone(), Self::insert(Some(right), entry, value))
                    };
                }
                cut
            }
        };
        // A new parent above the old subtree. Its cut is the first key
        // with the common prefix followed by a one at the branching bit.
        debug_assert_ne!(entry, prefix);
        let bit = 1u32 << (entry ^ prefix).ilog2();
        let cut = (entry & !(bit - 1)) | bit;
        let leaf = Arc::new(Self::Leaf(entry, value));
        if entry < cut {
            Self::fork(cut, leaf, root.clone())
        } else {
            Self::fork(cut, root.clone(), leaf)
        }
    }

    fn without(&self, entry: u32) -> Option<Arc<Self>> {
        match self {
            Self::Leaf(key, _) => {
                debug_assert_eq!(*key, entry);
                None
            }
            Self::Fork {
                cut, left, right, ..
            } => Some(if entry < *cut {
                match left.without(entry) {
                    Some(new) => Self::fork(*cut, new, right.clone()),
                    None => right.clone(),
                }
            } else {
                match right.without(entry) {
                    Some(new) => Self::fork(*cut, left.clone(), new),
                    None => left.clone(),
                }
            }),
        }
    }

    /// Count keys strictly below entry, even when entry is absent.
    fn before(&self, entry: u32) -> usize {
        match self {
            Self::Leaf(key, _) => usize::from(*key < entry),
            Self::Fork {
                cut, left, right, ..
            } => {
                if entry < *cut {
                    left.before(entry)
                } else {
                    left.size() + right.before(entry)
                }
            }
        }
    }

    fn at(&self, id: usize) -> &T {
        match self {
            Self::Leaf(_, value) => {
                debug_assert_eq!(id, 0);
                value
            }
            Self::Fork { left, right, .. } => {
                if id < left.size() {
                    left.at(id)
                } else {
                    right.at(id - left.size())
                }
            }
        }
    }

    /// Select a surviving base row. At cut there were originally cut rows
    /// to the left, of which left.size() have been removed. The caller has
    /// already added back all holes preceding this subtree.
    fn skip_holes(&self, id: usize) -> usize {
        match self {
            Self::Leaf(key, _) => id + usize::from(id >= *key as usize),
            Self::Fork {
                cut, left, right, ..
            } => {
                if id < *cut as usize - left.size() {
                    left.skip_holes(id)
                } else {
                    right.skip_holes(id + left.size())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_follow_dense_rows_across_forks() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Order>();
        let base: Vec<_> = (0..137).map(|i| [i, 0, 1]).collect();
        let mut order = Order::new(base.len());
        let mut rows: Vec<_> = base.iter().map(|&row| (row[0], row)).collect();
        let check = |order: &Order, rows: &[(u32, Triple)]| {
            assert_eq!(order.len(), rows.len());
            for (id, &(entry, row)) in rows.iter().enumerate() {
                assert_eq!(order.number(entry) as usize, id);
                assert_eq!(*order.get(&base, id), row);
            }
        };
        for step in 0..320 {
            let prior = (order.clone(), rows.clone());
            order.remove(rows.remove((step * 47) % rows.len()).0);
            let row = [step as u32, 2, 3];
            rows.push((order.append(row).unwrap(), row));
            check(&order, &rows);
            check(&prior.0, &prior.1);
        }
        while let Some((entry, _)) = rows.pop() {
            order.remove(entry);
            check(&order, &rows);
        }
    }
}
