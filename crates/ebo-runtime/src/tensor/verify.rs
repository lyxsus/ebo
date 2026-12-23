//! Freivalds' check for exact matrix products. For a random vector r, the
//! products C r and A (B r) agree whenever C = A B. A wrong C passes with
//! probability at most 1 / (2^61 - 1). The check visits each nonzero input
//! and each output once, so it costs far less than another multiplication.
use super::{Algebra, Relation, Result, err};
use std::hash::{BuildHasher, RandomState};

const PRIME: u64 = (1 << 61) - 1;

fn add(a: u64, b: u64) -> u64 {
    (a + b) % PRIME
}
fn mul(a: u64, b: u64) -> u64 {
    (u128::from(a) * u128::from(b) % u128::from(PRIME)) as u64
}

type Entry = (usize, usize, u64);

/// `counts` is row-major with `columns` entries in each row.
fn agrees(
    left: impl Iterator<Item = Entry>,
    right: impl Iterator<Item = Entry>,
    counts: &[u32],
    [depth, columns]: [usize; 2],
) -> bool {
    // The standard library seeds each state from the operating system.
    let seed = RandomState::new();
    let probe: Vec<u64> = (0..columns).map(|j| seed.hash_one(j) % PRIME).collect();
    let mut inner = vec![0; depth];
    for (h, j, v) in right {
        inner[h] = add(inner[h], mul(v % PRIME, probe[j]));
    }
    let mut expected = vec![0; counts.len() / columns];
    for (i, h, v) in left {
        expected[i] = add(expected[i], mul(v % PRIME, inner[h]));
    }
    counts
        .chunks_exact(columns)
        .zip(expected)
        .all(|(row, want)| {
            let got = row.iter().zip(&probe).fold(0, |sum, (&c, &r)| match c {
                0 => sum,
                c => add(sum, mul(u64::from(c), r)),
            });
            got == want
        })
}

/// Check row-major `counts` against the product of two row-major matrices
/// that share an axis of length `k`.
pub fn verify_counts(a: &[u32], b: &[u32], counts: &[u32], k: usize) -> bool {
    if k == 0 || !a.len().is_multiple_of(k) || !b.len().is_multiple_of(k) {
        return false;
    }
    let (m, n) = (a.len() / k, b.len() / k);
    if counts.len() != m * n {
        return false;
    }
    if counts.is_empty() {
        return true;
    }
    let entries = |data: &'_ [u32], width: usize| {
        data.iter()
            .enumerate()
            .filter(|(_, v)| **v != 0)
            .map(|(at, &v)| (at / width, at % width, u64::from(v)))
            .collect::<Vec<_>>()
    };
    agrees(
        entries(a, k).into_iter(),
        entries(b, n).into_iter(),
        counts,
        [k, n],
    )
}

impl Relation {
    /// Attach this contraction's keys to counts from a device. Reject counts
    /// that are not the product of the two inputs.
    pub(crate) fn with_counts(
        &self,
        right: &Self,
        algebra: Algebra,
        counts: &[u32],
    ) -> Result<Self> {
        self.compatible(right, algebra)?;
        let (m, k) = self.dimensions();
        let n = right.dimensions().1;
        let entries = |r: &Self| {
            r.cells
                .iter()
                .map(|(&(i, j), &v)| (i, j, v))
                .collect::<Vec<_>>()
        };
        if algebra == Algebra::Provenance
            || counts.len() != m * n
            || (!counts.is_empty()
                && !agrees(
                    entries(self).into_iter(),
                    entries(right).into_iter(),
                    counts,
                    [k, n],
                ))
        {
            return Err(err("device returned a wrong product"));
        }
        let cells = counts
            .iter()
            .enumerate()
            .filter(|(_, count)| **count != 0)
            .map(|(at, &count)| {
                let weight = match algebra {
                    Algebra::Boolean => 1,
                    _ => u64::from(count),
                };
                ((at / n, at % n), weight)
            });
        Self::new(self.rows.clone(), right.columns.clone(), algebra, cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Ground,
        tensor::{Axis, Permission},
    };

    fn axis(space: &str, n: usize) -> Axis {
        let keys = (0..n).map(|i| Ground::Other(format!("\"k{i}\"").into()));
        Axis::new(space, keys.collect(), "v1").unwrap()
    }
    fn matrix(rows: &Axis, columns: &Axis, step: usize) -> Relation {
        let n = columns.keys().len();
        let cells = (0..rows.keys().len() * n)
            .filter(|at| at * at % step < 2)
            .map(|at| ((at / n, at % n), 1));
        Relation::new(rows.clone(), Some(columns.clone()), Algebra::Boolean, cells).unwrap()
    }

    #[test]
    fn device_counts_become_the_exact_relation_or_an_error() {
        let (rows, shared, columns) = (axis("a", 5), axis("b", 7), axis("c", 6));
        let (a, b) = (matrix(&rows, &shared, 5), matrix(&shared, &columns, 3));
        let exact = a
            .contract(&b, Algebra::Natural, Permission::ReferenceOnly)
            .unwrap();
        let mut counts: Vec<u32> = (0..30)
            .map(|at| exact.get(at / 6, at % 6).unwrap() as u32)
            .collect();
        for algebra in [Algebra::Natural, Algebra::Boolean] {
            let reference = a.contract(&b, algebra, Permission::ReferenceOnly).unwrap();
            let result = a.with_counts(&b, algebra, &counts).unwrap();
            assert!(result.equivalent(&reference));
            assert!(a.with_counts(&b, algebra, &counts[1..]).is_err());
            // One wrong count anywhere is caught, even if the total is right.
            for at in 0..counts.len() {
                counts[at] += 1;
                assert!(a.with_counts(&b, algebra, &counts).is_err());
                let other = (at + 1) % counts.len();
                if counts[other] > 0 {
                    counts[other] -= 1;
                    assert!(a.with_counts(&b, algebra, &counts).is_err());
                    counts[other] += 1;
                }
                counts[at] -= 1;
            }
        }
        assert!(b.with_counts(&a, Algebra::Natural, &counts).is_err());
    }

    #[test]
    fn slices_check_shape_and_values() {
        let (a, b) = ([1, 1, 0, 1], [1, 0, 1, 1]);
        assert!(verify_counts(&a, &b, &[2, 1, 1, 1], 2));
        assert!(!verify_counts(&a, &b, &[1, 1, 1, 1], 2));
        assert!(!verify_counts(&a, &b, &[2, 1, 1], 2));
        assert!(!verify_counts(&a, &b, &[2, 1, 1, 1], 3));
        assert!(!verify_counts(&a, &b, &[], 0));
    }
}
