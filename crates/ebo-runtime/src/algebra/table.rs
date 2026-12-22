//! The rows of an answer in key order. Every distinct term is stored once, in
//! order, and a row names it by position. Numbers therefore compare like the
//! terms they stand for, and a row needs a few bytes instead of several blocks.
use super::{Key, Proof};
use crate::Ground;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fmt,
    ops::{Index, Range},
    rc::Rc,
};

pub(crate) type Terms = Rc<[Ground]>;

/// A position in one of the arrays below.
pub(super) fn number(n: usize) -> u32 {
    u32::try_from(n).expect("an answer holds fewer than 2^32 entries")
}

pub struct Table<S> {
    terms: Terms,
    width: usize,
    len: usize,
    cells: Vec<u32>,
    /// Where the proofs of each key end.
    ends: Vec<u32>,
    /// Where the steps of each proof end.
    stops: Vec<u32>,
    steps: Vec<S>,
}

impl<S: Clone> Clone for Table<S> {
    fn clone(&self) -> Self {
        Self {
            terms: self.terms.clone(),
            width: self.width,
            len: self.len,
            cells: self.cells.clone(),
            ends: self.ends.clone(),
            stops: self.stops.clone(),
            steps: self.steps.clone(),
        }
    }
}

impl<S: fmt::Debug> fmt::Debug for Table<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// One key of a table.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    terms: &'a [Ground],
    cells: &'a [u32],
}

impl<'a> Row<'a> {
    pub fn iter(self) -> Cells<'a> {
        Cells(self)
    }
    pub fn at(self, column: usize) -> &'a Ground {
        &self.terms[self.cells[column] as usize]
    }
    pub fn to_vec(self) -> Key {
        self.iter().cloned().collect()
    }
    fn order(self, key: &[Ground]) -> Ordering {
        self.iter().cmp(key)
    }
}
/// The terms of one key.
#[derive(Clone)]
pub struct Cells<'a>(Row<'a>);
impl<'a> Iterator for Cells<'a> {
    type Item = &'a Ground;
    fn next(&mut self) -> Option<&'a Ground> {
        let (&cell, rest) = self.0.cells.split_first()?;
        self.0.cells = rest;
        Some(&self.0.terms[cell as usize])
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.0.cells.len(), Some(self.0.cells.len()))
    }
}
impl ExactSizeIterator for Cells<'_> {}
impl<'a> IntoIterator for Row<'a> {
    type Item = &'a Ground;
    type IntoIter = Cells<'a>;
    fn into_iter(self) -> Cells<'a> {
        Cells(self)
    }
}
impl Index<usize> for Row<'_> {
    type Output = Ground;
    fn index(&self, column: usize) -> &Ground {
        self.at(column)
    }
}
impl PartialEq for Row<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl fmt::Debug for Row<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// All proofs of one key.
pub struct Proofs<'a, S> {
    stops: &'a [u32],
    start: usize,
    steps: &'a [S],
}
impl<S> Clone for Proofs<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<S> Copy for Proofs<'_, S> {}

impl<'a, S> Proofs<'a, S> {
    pub fn len(self) -> usize {
        self.stops.len()
    }
    pub fn is_empty(self) -> bool {
        self.stops.is_empty()
    }
    pub fn get(self, i: usize) -> &'a [S] {
        let start = i
            .checked_sub(1)
            .map_or(self.start, |i| self.stops[i] as usize);
        &self.steps[start..self.stops[i] as usize]
    }
    pub fn iter(self) -> impl ExactSizeIterator<Item = &'a [S]> {
        (0..self.len()).map(move |i| self.get(i))
    }
    /// The steps of all proofs.
    pub fn steps(self) -> &'a [S] {
        match self.stops.last() {
            Some(&end) => &self.steps[self.start..end as usize],
            None => &[],
        }
    }
}
impl<S: Clone> Proofs<'_, S> {
    pub fn to_vec(self) -> Vec<Proof<S>> {
        self.iter().map(<[S]>::to_vec).collect()
    }
}
impl<S> Index<usize> for Proofs<'_, S> {
    type Output = [S];
    fn index(&self, i: usize) -> &[S] {
        self.get(i)
    }
}
impl<S: fmt::Debug> fmt::Debug for Proofs<'_, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<S> Table<S> {
    pub(crate) fn new(terms: Terms, width: usize) -> Self {
        Self {
            terms,
            width,
            len: 0,
            cells: Vec::new(),
            ends: Vec::new(),
            stops: Vec::new(),
            steps: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// The number of proofs of all keys.
    pub fn proofs(&self) -> usize {
        self.stops.len()
    }
    pub fn key(&self, i: usize) -> Row<'_> {
        Row {
            terms: &self.terms,
            cells: self.cells(i),
        }
    }
    pub fn value(&self, i: usize) -> Proofs<'_, S> {
        let Range { start, end } = self.span(i);
        Proofs {
            stops: &self.stops[start..end],
            start: self.stop(start),
            steps: &self.steps,
        }
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (Row<'_>, Proofs<'_, S>)> {
        (0..self.len).map(|i| (self.key(i), self.value(i)))
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = Row<'_>> + Clone {
        (0..self.len).map(|i| self.key(i))
    }
    pub fn values(&self) -> impl ExactSizeIterator<Item = Proofs<'_, S>> {
        (0..self.len).map(|i| self.value(i))
    }
    /// The steps of all proofs of all keys, in order.
    pub fn steps(&self) -> &[S] {
        &self.steps
    }

    pub fn find(&self, key: &[Ground]) -> Option<usize> {
        let (mut low, mut high) = (0, self.len);
        while low < high {
            let middle = low.midpoint(high);
            match self.key(middle).order(key) {
                Ordering::Less => low = middle + 1,
                Ordering::Equal => return Some(middle),
                Ordering::Greater => high = middle,
            }
        }
        None
    }
    pub fn get(&self, key: &[Ground]) -> Option<Proofs<'_, S>> {
        self.find(key).map(|i| self.value(i))
    }
    pub fn contains_key(&self, key: &[Ground]) -> bool {
        self.find(key).is_some()
    }

    pub(super) fn terms(&self) -> &Terms {
        &self.terms
    }
    pub(super) fn cells(&self, i: usize) -> &[u32] {
        &self.cells[i * self.width..][..self.width]
    }
    fn span(&self, i: usize) -> Range<usize> {
        let start = i.checked_sub(1).map_or(0, |i| self.ends[i] as usize);
        start..self.ends[i] as usize
    }
    fn stop(&self, proof: usize) -> usize {
        proof.checked_sub(1).map_or(0, |i| self.stops[i] as usize)
    }

    /// Start the next key. It must follow all earlier ones.
    pub(super) fn open(&mut self, cells: impl IntoIterator<Item = u32>) {
        self.cells.extend(cells);
        self.len += 1;
        self.ends.push(number(self.stops.len()));
        debug_assert_eq!(self.cells.len(), self.len * self.width);
        debug_assert!(self.len < 2 || self.cells(self.len - 2) < self.cells(self.len - 1));
    }
    /// Add a proof to the last key.
    pub(super) fn prove(&mut self, steps: impl IntoIterator<Item = S>) {
        self.steps.extend(steps);
        self.stops.push(number(self.steps.len()));
        *self.ends.last_mut().expect("an open key") = number(self.stops.len());
    }

    /// A key per run of equal cells, with one proof of one step per match.
    /// `cells` holds the matches row by row, in any order.
    pub(crate) fn matched(
        terms: Terms,
        width: usize,
        cells: &[u32],
        count: usize,
        step: impl Fn(u32) -> S,
    ) -> Self {
        let mut table = Self::new(terms, width);
        table.stops.reserve_exact(count);
        table.steps.reserve_exact(count);
        let row = |i: u32| &cells[i as usize * width..][..width];
        let mut last = None;
        for i in sorted(cells, width, count) {
            if last.is_none_or(|last| row(last) != row(i)) {
                table.open(row(i).iter().copied());
                last = Some(i);
            }
            table.prove([step(i)]);
        }
        table.cells.shrink_to_fit();
        table.ends.shrink_to_fit();
        table
    }
}

impl<S: Clone> Table<S> {
    /// Collect rows of other tables under new keys. Rows with equal keys
    /// contribute their proofs in the order given.
    pub(super) fn gathered(
        terms: Terms,
        width: usize,
        cells: &[u32],
        sources: &[(&Self, u32)],
    ) -> Self {
        let mut table = Self::new(terms, width);
        let row = |i: u32| &cells[i as usize * width..][..width];
        let mut last = None;
        for i in sorted(cells, width, sources.len()) {
            if last.is_none_or(|last| row(last) != row(i)) {
                table.open(row(i).iter().copied());
                last = Some(i);
            }
            let (source, at) = sources[i as usize];
            for proof in source.value(at as usize).iter() {
                table.prove(proof.iter().cloned());
            }
        }
        table
    }

    /// Drop terms that no row uses, once they outweigh the rows.
    pub(super) fn trimmed(mut self) -> Self {
        if self.terms.len() > 64 + 2 * self.cells.len() {
            let mut used = self.cells.clone();
            used.sort_unstable();
            used.dedup();
            let place = |cell: u32| number(used.binary_search(&cell).unwrap());
            self.cells.iter_mut().for_each(|cell| *cell = place(*cell));
            self.terms = used
                .iter()
                .map(|&i| self.terms[i as usize].clone())
                .collect();
        }
        self
    }
}

impl<'a, S> IntoIterator for &'a Table<S> {
    type Item = (Row<'a>, Proofs<'a, S>);
    type IntoIter = Box<dyn ExactSizeIterator<Item = Self::Item> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl<S> From<BTreeMap<Key, Vec<Proof<S>>>> for Table<S> {
    fn from(rows: BTreeMap<Key, Vec<Proof<S>>>) -> Self {
        let width = rows.keys().next().map_or(0, Vec::len);
        let mut terms: Vec<_> = rows.keys().flatten().cloned().collect();
        terms.sort_unstable();
        terms.dedup();
        let mut table = Self::new(terms.into(), width);
        for (key, proofs) in rows {
            let terms = table.terms.clone();
            table.open(
                key.iter()
                    .map(|term| number(terms.binary_search(term).unwrap())),
            );
            proofs.into_iter().for_each(|proof| table.prove(proof));
        }
        table
    }
}

/// The order of the rows by their cells, keeping equal rows in place.
pub(super) fn sorted(cells: &[u32], width: usize, count: usize) -> Vec<u32> {
    let count = number(count);
    match width {
        0 => (0..count).collect(),
        // One or two cells fit a machine word, which sorts much faster.
        1 | 2 => {
            let word = |row: &[u32]| {
                row.iter()
                    .fold(0, |word, &cell| word << 32 | u64::from(cell))
            };
            let mut keyed: Vec<_> = cells.chunks_exact(width).map(word).zip(0..count).collect();
            if !keyed.is_sorted() {
                keyed.sort_unstable();
            }
            keyed.into_iter().map(|(_, i)| i).collect()
        }
        _ => {
            let row = |i: u32| &cells[i as usize * width..][..width];
            let mut order: Vec<_> = (0..count).collect();
            order.sort_by(|&a, &b| row(a).cmp(row(b)));
            order
        }
    }
}

/// One dictionary for two tables, with the new number of every old term.
pub(super) fn align(a: &Terms, b: &Terms) -> (Terms, Vec<u32>, Vec<u32>) {
    if Rc::ptr_eq(a, b) || a == b {
        let same: Vec<_> = (0..number(a.len())).collect();
        return (a.clone(), same.clone(), same);
    }
    let mut terms = Vec::with_capacity(a.len() + b.len());
    let mut left = Vec::with_capacity(a.len());
    let mut right = Vec::with_capacity(b.len());
    while left.len() < a.len() || right.len() < b.len() {
        let order = match (a.get(left.len()), b.get(right.len())) {
            (Some(x), Some(y)) => x.cmp(y),
            (Some(_), None) => Ordering::Less,
            _ => Ordering::Greater,
        };
        let next = number(terms.len());
        terms.push(if order == Ordering::Greater {
            b[right.len()].clone()
        } else {
            a[left.len()].clone()
        });
        if order != Ordering::Greater {
            left.push(next);
        }
        if order != Ordering::Less {
            right.push(next);
        }
    }
    (terms.into(), left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(name: &str) -> Ground {
        Ground::Other(format!("\"{name}\"").into())
    }

    fn table(rows: &[(&[&str], &[&[u8]])]) -> Table<u8> {
        let mut map = BTreeMap::<Key, Vec<Proof<u8>>>::new();
        for (key, proofs) in rows {
            map.entry(key.iter().map(|name| term(name)).collect())
                .or_default()
                .extend(proofs.iter().map(|proof| proof.to_vec()));
        }
        map.into()
    }

    #[test]
    fn rows_come_back_in_key_order_with_all_proofs() {
        let t = table(&[(&["b", "a"], &[&[1, 2], &[]]), (&["a", "c"], &[&[3]])]);
        assert_eq!((t.len(), t.proofs(), t.steps()), (2, 3, &[3, 1, 2][..]));
        assert_eq!(t.key(0).to_vec(), [term("a"), term("c")]);
        let last = t.get(&[term("b"), term("a")]).unwrap();
        assert_eq!(last.to_vec(), [vec![1, 2], vec![]]);
        assert!(!t.contains_key(&[term("a"), term("a")]));
        assert!(!t.contains_key(&[term("d"), term("a")]));
    }

    #[test]
    fn matches_are_grouped_in_the_order_found() {
        let terms: Terms = ["a", "b", "c"].map(term).into();
        for width in 1..4 {
            let cells: Vec<_> = [2, 0, 2, 1, 0]
                .into_iter()
                .flat_map(|c| vec![c; width])
                .collect();
            let t = Table::matched(terms.clone(), width, &cells, 5, |i| i);
            assert_eq!(t.steps(), [1, 4, 3, 0, 2]);
            let sizes: Vec<_> = t.values().map(Proofs::len).collect();
            assert_eq!(sizes, [2, 1, 2]);
        }
    }

    #[test]
    fn two_dictionaries_become_one_in_order() {
        let a: Terms = ["a", "c", "d"].map(term).into();
        let b: Terms = ["b", "c", "e"].map(term).into();
        let (all, left, right) = align(&a, &b);
        assert_eq!(all[..], ["a", "b", "c", "d", "e"].map(term));
        assert_eq!((left, right), (vec![0, 2, 3], vec![1, 2, 4]));
    }

    #[test]
    fn unused_terms_are_dropped_without_changing_rows() {
        let names: Vec<_> = (100..300).map(|i| term(&i.to_string())).collect();
        let t = Table::matched(names.into(), 1, &[150, 7], 2, |i| i);
        let before: Vec<_> = t.keys().map(Row::to_vec).collect();
        let t = t.trimmed();
        assert_eq!(t.terms.len(), 2);
        assert!(t.keys().map(Row::to_vec).eq(before));
    }
}
