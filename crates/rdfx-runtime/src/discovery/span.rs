//! Exact elimination on coefficient rows. The original observations stay
//! intact. A pivot records its coordinates in that original basis.
use crate::exact::Number;
use num_traits::{One, Zero};

pub(super) type Row = Vec<Number>;

pub(super) fn add_scaled(to: &mut [Number], from: &[Number], k: &Number) {
    if !k.is_zero() {
        for (v, x) in to.iter_mut().zip(from) {
            if !x.is_zero() {
                *v += k * x;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Span {
    pub rows: Vec<Row>,
    pivots: Vec<(usize, Row, Row)>,
}

impl Span {
    fn reduce(&self, mut row: Row) -> (Row, Row) {
        let mut coords = vec![Number::zero(); self.rows.len()];
        for (col, pivot, weights) in &self.pivots {
            let k = row[*col].clone();
            add_scaled(&mut coords, weights, &k);
            add_scaled(&mut row, pivot, &-k);
        }
        (row, coords)
    }

    /// Returns false for a dependent row. Insertion order breaks ties.
    pub fn extend(&mut self, row: Row) -> bool {
        let (mut rest, mut weights) = self.reduce(row.clone());
        let Some(col) = rest.iter().position(|v| !v.is_zero()) else {
            return false;
        };
        let scale = rest[col].recip();
        for x in &mut rest {
            *x *= &scale;
        }
        for x in &mut weights {
            *x *= -&scale;
        }
        weights.push(scale);
        self.pivots.push((col, rest, weights));
        self.rows.push(row);
        true
    }

    pub fn coordinates(&self, row: &Row) -> Option<Row> {
        let (rest, weights) = self.reduce(row.clone());
        rest.iter().all(Zero::is_zero).then_some(weights)
    }

    /// Solve the homogeneous equations, setting one non-pivot column to one.
    pub fn kernel(&self, width: usize) -> impl Iterator<Item = Row> + '_ {
        (0..width)
            .filter(|i| self.pivots.iter().all(|p| p.0 != *i))
            .map(move |i| {
                let mut x = vec![Number::zero(); width];
                x[i] = Number::one();
                for (col, equation, _) in self.pivots.iter().rev() {
                    x[*col] = -dot(equation, &x);
                }
                x
            })
    }

    pub fn minor(&self) -> Vec<usize> {
        self.pivots.iter().map(|p| p.0).collect()
    }
}

pub(super) fn dot(a: &[Number], b: &[Number]) -> Number {
    a.iter()
        .zip(b)
        .filter(|(x, y)| !x.is_zero() && !y.is_zero())
        .map(|(x, y)| x * y)
        .sum()
}

/// Replay by multiplication, independently of the elimination transcript.
pub(super) fn reconstruct(weights: &[Number], basis: &[Row], expected: &Row) -> bool {
    if weights.len() != basis.len() || basis.iter().any(|r| r.len() != expected.len()) {
        return false;
    }
    let mut actual = vec![Number::zero(); expected.len()];
    for (k, row) in weights.iter().zip(basis) {
        add_scaled(&mut actual, row, k);
    }
    actual == *expected
}

pub(super) fn strings(row: &[Number]) -> Vec<String> {
    row.iter().map(ToString::to_string).collect()
}

pub(super) fn matrix(rows: &[Row]) -> Vec<Vec<String>> {
    rows.iter().map(|r| strings(r)).collect()
}
