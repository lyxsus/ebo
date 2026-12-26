//! Stable equijoins of Int64 key columns. The database decides how to
//! handle unbound values, outer joins, projection and solution modifiers.
use std::{
    cmp::Ordering,
    collections::HashMap,
    hash::{Hash, Hasher},
    ops::Range,
};

type Checked<T> = Result<T, String>;
type Cell = [u8; 8];
type Columns<'a> = &'a [&'a [Cell]];

const CHECK: usize = 1 << 15;
// An initial conservative limit, not a calibrated performance crossover.
// A caller's memory allowance remains authoritative.
const HASH_ROWS: usize = 8192;
// Non-merge probes may cache a compact range per left row rather than
// repeating key lookup. Bound this optional scratch to 4 MiB.
const CACHE_ROWS: usize = 1 << 19;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pairs {
    pub left: Vec<Cell>,
    pub right: Vec<Cell>,
    pub algorithm: &'static str,
}

#[derive(Clone, Copy)]
struct Row<'a> {
    keys: Columns<'a>,
    index: usize,
}

impl Row<'_> {
    fn compare(self, other: Self) -> Ordering {
        if self.keys.len() == 1 {
            return i64::from_le_bytes(self.keys[0][self.index])
                .cmp(&i64::from_le_bytes(other.keys[0][other.index]));
        }
        self.keys
            .iter()
            .zip(other.keys)
            .map(|(a, b)| {
                i64::from_le_bytes(a[self.index]).cmp(&i64::from_le_bytes(b[other.index]))
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialEq for Row<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.keys.len() == other.keys.len()
            && self
                .keys
                .iter()
                .zip(other.keys)
                .all(|(a, b)| a[self.index] == b[other.index])
    }
}
impl Eq for Row<'_> {}
impl Hash for Row<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for key in self.keys {
            state.write_u64(u64::from_le_bytes(key[self.index]));
        }
    }
}

fn row(keys: Columns<'_>, index: usize) -> Row<'_> {
    Row { keys, index }
}

fn count(keys: Columns<'_>) -> Checked<usize> {
    let n = keys
        .first()
        .ok_or("expected at least one join key column")?
        .len();
    if keys.iter().any(|key| key.len() != n) {
        return Err("join key columns differ in length".into());
    }
    if i64::try_from(n).is_err() {
        return Err("too many join rows".into());
    }
    Ok(n)
}

fn sorted(keys: Columns<'_>, n: usize, check: &impl Fn(usize) -> Checked<()>) -> Checked<bool> {
    for i in 1..n {
        if i % CHECK == 0 {
            check(0)?;
        }
        if row(keys, i - 1).compare(row(keys, i)).is_gt() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn reserved<T>(n: usize) -> Checked<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .map_err(|_| "too many join positions")?;
    Ok(out)
}

struct Matches<'a> {
    order: Option<&'a [usize]>,
    range: Range<usize>,
}
impl Matches<'_> {
    fn len(&self) -> usize {
        self.range.len()
    }
    fn original(&self, at: usize) -> usize {
        self.order.map_or(at, |rows| rows[at])
    }
}

struct Ordered<'a> {
    right: Columns<'a>,
    order: Option<Vec<usize>>,
    n: usize,
}
impl Ordered<'_> {
    fn original(&self, at: usize) -> usize {
        self.order.as_ref().map_or(at, |rows| rows[at])
    }
    fn compare(&self, at: usize, wanted: Row<'_>) -> Ordering {
        row(self.right, self.original(at)).compare(wanted)
    }
    fn lower(&self, wanted: Row<'_>) -> usize {
        if self.right.len() == 1 {
            let key = i64::from_le_bytes(wanted.keys[0][wanted.index]);
            let values = self.right[0];
            return if let Some(order) = &self.order {
                order.partition_point(|&i| i64::from_le_bytes(values[i]) < key)
            } else {
                values.partition_point(|i| i64::from_le_bytes(*i) < key)
            };
        }
        let (mut low, mut high) = (0, self.n);
        while low < high {
            let mid = low + (high - low) / 2;
            if self.compare(mid, wanted).is_lt() {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }
    fn upper(&self, wanted: Row<'_>, mut low: usize) -> usize {
        if self.right.len() == 1 {
            let key = i64::from_le_bytes(wanted.keys[0][wanted.index]);
            let values = self.right[0];
            return low
                + if let Some(order) = &self.order {
                    order[low..].partition_point(|&i| i64::from_le_bytes(values[i]) <= key)
                } else {
                    values[low..].partition_point(|i| i64::from_le_bytes(*i) <= key)
                };
        }
        let mut high = self.n;
        while low < high {
            let mid = low + (high - low) / 2;
            if self.compare(mid, wanted).is_le() {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }

    fn walk(
        &self,
        left: Columns<'_>,
        n: usize,
        merge: bool,
        check: &impl Fn(usize) -> Checked<()>,
        mut visit: impl FnMut(usize, Matches<'_>) -> Checked<()>,
    ) -> Checked<()> {
        let mut cursor = 0;
        let mut span = 0..0;
        for i in 0..n {
            if i % CHECK == 0 {
                check(0)?;
            }
            let wanted = row(left, i);
            // Consecutive duplicate left keys share the same entire right
            // range; their output multiplicities are *not* compressed.
            if i == 0 || row(left, i - 1) != wanted {
                span = if merge {
                    while cursor < self.n && self.compare(cursor, wanted).is_lt() {
                        if cursor % CHECK == 0 {
                            check(0)?;
                        }
                        cursor += 1;
                    }
                    let first = cursor;
                    while cursor < self.n && self.compare(cursor, wanted).is_eq() {
                        if cursor % CHECK == 0 {
                            check(0)?;
                        }
                        cursor += 1;
                    }
                    first..cursor
                } else {
                    let first = self.lower(wanted);
                    first..self.upper(wanted, first)
                };
            }
            visit(
                i,
                Matches {
                    order: self.order.as_deref(),
                    range: span.clone(),
                },
            )?;
        }
        Ok(())
    }
}

struct Group {
    end: usize,
    count: usize,
}
struct Hashed<'a> {
    index: HashMap<Row<'a>, usize>,
    groups: Vec<Group>,
    ordered: Vec<usize>,
}

impl<'a> Hashed<'a> {
    fn make(right: Columns<'a>, n: usize, check: &impl Fn(usize) -> Checked<()>) -> Checked<Self> {
        // Conservative worst-case hash overhead, owners, group metadata and
        // the final ordered right-row array. Use a randomized hasher and
        // compare all actual key cells, not merely the hash fingerprint.
        let scratch = n
            .checked_mul(128)
            .and_then(|n| n.checked_add(4096))
            .ok_or("join hash index too large")?;
        check(scratch)?;
        let mut index = HashMap::new();
        index
            .try_reserve(n)
            .map_err(|_| "join hash index too large")?;
        let mut groups: Vec<Group> = reserved(n)?;
        let mut owners = reserved(n)?;
        let mut ordered = reserved(n)?;
        check(0)?;
        for i in 0..n {
            let g = *index.entry(row(right, i)).or_insert_with(|| {
                let g = groups.len();
                groups.push(Group { end: 0, count: 0 });
                g
            });
            groups[g].count += 1;
            owners.push(g);
        }
        let mut start = 0;
        for group in &mut groups {
            group.end = start;
            start += group.count;
        }
        ordered.resize(n, 0);
        for (i, g) in owners.into_iter().enumerate() {
            let group = &mut groups[g];
            ordered[group.end] = i;
            group.end += 1;
        }
        check(0)?;
        Ok(Self {
            index,
            groups,
            ordered,
        })
    }

    fn walk(
        &self,
        left: Columns<'a>,
        n: usize,
        check: &impl Fn(usize) -> Checked<()>,
        mut visit: impl FnMut(usize, Matches<'_>) -> Checked<()>,
    ) -> Checked<()> {
        let mut span = 0..0;
        for i in 0..n {
            if i % CHECK == 0 {
                check(0)?;
            }
            let wanted = row(left, i);
            if i == 0 || row(left, i - 1) != wanted {
                span = self.index.get(&wanted).map_or(0..0, |&g| {
                    let group = &self.groups[g];
                    group.end - group.count..group.end
                });
            }
            visit(
                i,
                Matches {
                    order: Some(&self.ordered),
                    range: span.clone(),
                },
            )?;
        }
        Ok(())
    }
}

enum Index<'a> {
    Ordered(Ordered<'a>, bool),
    Hashed(Hashed<'a>),
}
impl<'a> Index<'a> {
    fn order(&self) -> Option<&[usize]> {
        match self {
            Self::Ordered(order, _) => order.order.as_deref(),
            Self::Hashed(hash) => Some(&hash.ordered),
        }
    }

    fn walk(
        &self,
        left: Columns<'a>,
        n: usize,
        check: &impl Fn(usize) -> Checked<()>,
        visit: impl FnMut(usize, Matches<'_>) -> Checked<()>,
    ) -> Checked<()> {
        match self {
            Self::Ordered(order, merge) => order.walk(left, n, *merge, check, visit),
            Self::Hashed(hash) => hash.walk(left, n, check, visit),
        }
    }
}

/// An ordered pair for every equal key, with duplicates and original
/// left-major/right-minor row order. Nothing in this operation assigns a
/// special meaning to a negative identifier. Empty key lists are not
/// cross joins: that would require explicit input row counts.
pub(super) fn pairs<'a>(
    left: Columns<'a>,
    right: Columns<'a>,
    check: impl Fn(usize) -> Checked<()>,
) -> Checked<Pairs> {
    let (n, m) = (count(left)?, count(right)?);
    if left.len() != right.len() {
        return Err("join key arity differs".into());
    }
    check(0)?;
    if n == 0 || m == 0 {
        return Ok(Pairs {
            left: vec![],
            right: vec![],
            algorithm: "empty",
        });
    }
    let right_sorted = sorted(right, m, &check)?;
    let left_sorted = sorted(left, n, &check)?;
    let (index, algorithm) = if right_sorted {
        (
            Index::Ordered(
                Ordered {
                    right,
                    order: None,
                    n: m,
                },
                left_sorted,
            ),
            if left_sorted { "merge" } else { "binaryProbe" },
        )
    } else if m <= HASH_ROWS && n >= 32 {
        (Index::Hashed(Hashed::make(right, m, &check)?), "hash")
    } else {
        check(
            m.checked_mul(size_of::<usize>())
                .ok_or("join sort index too large")?,
        )?;
        let mut order = reserved(m)?;
        order.extend(0..m);
        if right.len() == 1 {
            order.sort_unstable_by_key(|&i| (i64::from_le_bytes(right[0][i]), i));
        } else {
            order.sort_unstable_by(|&a, &b| {
                row(right, a).compare(row(right, b)).then_with(|| a.cmp(&b))
            });
        }
        check(0)?;
        (
            Index::Ordered(
                Ordered {
                    right,
                    order: Some(order),
                    n: m,
                },
                left_sorted,
            ),
            if left_sorted {
                "sortedMerge"
            } else {
                "sortedProbe"
            },
        )
    };
    let cache =
        !matches!(&index, Index::Ordered(_, true)) && n <= CACHE_ROWS && u32::try_from(m).is_ok();
    let mut spans = if cache {
        check(n * size_of::<u64>())?;
        reserved(n)?
    } else {
        Vec::new()
    };
    let mut total = 0usize;
    index.walk(left, n, &check, |_, matches| {
        total = total
            .checked_add(matches.len())
            .ok_or("too many join positions")?;
        if cache {
            spans.push(((matches.range.start as u64) << 32) | matches.range.end as u64);
        }
        Ok(())
    })?;
    let bytes = total
        .checked_mul(2 * size_of::<Cell>())
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or("too many join positions")?;
    check(bytes)?;
    let mut left_out = reserved(total)?;
    let mut right_out = reserved(total)?;
    let mut next_check = 0;
    let mut emit = |l, matches: Matches<'_>| {
        // Even one matching range can be very large.
        for begin in (matches.range.start..matches.range.end).step_by(CHECK) {
            if right_out.len() >= next_check {
                check(0)?;
                next_check = right_out.len().saturating_add(CHECK);
            }
            let end = (begin + CHECK).min(matches.range.end);
            left_out.extend(std::iter::repeat_n((l as i64).to_le_bytes(), end - begin));
            right_out.extend((begin..end).map(|at| (matches.original(at) as i64).to_le_bytes()));
        }
        Ok(())
    };
    if cache {
        for (l, span) in spans.into_iter().enumerate() {
            if l % CHECK == 0 {
                check(0)?;
            }
            emit(
                l,
                Matches {
                    order: index.order(),
                    range: ((span >> 32) as usize)..((span as u32) as usize),
                },
            )?;
        }
    } else {
        index.walk(left, n, &check, emit)?;
    }
    check(0)?;
    Ok(Pairs {
        left: left_out,
        right: right_out,
        algorithm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(values: &[Vec<i64>]) -> Vec<Vec<Cell>> {
        values
            .iter()
            .map(|v| v.iter().map(|x| x.to_le_bytes()).collect())
            .collect()
    }

    fn verify(left: &[Vec<i64>], right: &[Vec<i64>], expected_algorithm: &str) {
        let (a, b) = (cells(left), cells(right));
        let a: Vec<_> = a.iter().map(Vec::as_slice).collect();
        let b: Vec<_> = b.iter().map(Vec::as_slice).collect();
        let actual = pairs(&a, &b, |_| Ok(())).unwrap();
        let mut expected = Vec::new();
        for i in 0..left[0].len() {
            for j in 0..right[0].len() {
                if left.iter().zip(right).all(|(a, b)| a[i] == b[j]) {
                    expected.push(((i as i64).to_le_bytes(), (j as i64).to_le_bytes()));
                }
            }
        }
        let (left, right): (Vec<_>, Vec<_>) = expected.into_iter().unzip();
        assert_eq!(actual.left, left);
        assert_eq!(actual.right, right);
        assert_eq!(actual.algorithm, expected_algorithm);
    }

    #[test]
    fn all_physical_strategies_preserve_stable_bag_semantics() {
        verify(&[vec![1, 1, 2, 4]], &[vec![0, 1, 1, 2, 5]], "merge");
        verify(&[vec![4, 1, 2, 1]], &[vec![0, 1, 1, 2, 5]], "binaryProbe");
        verify(&[vec![-1, 1, 7]], &[vec![1, -1, 1, -3]], "sortedMerge");
        verify(
            &[vec![i64::MAX, i64::MIN, 1]],
            &[vec![1, i64::MAX, i64::MIN, 0, 1]],
            "sortedProbe",
        );
        verify(&[vec![]], &[vec![0]], "empty");
        verify(&[vec![0]], &[vec![]], "empty");
        let l: Vec<_> = (0..200).map(|i| (i * 31 % 19) - 9).collect();
        let r: Vec<_> = (0..300).map(|i| (i * 17 % 23) - 11).collect();
        verify(
            &[l.clone(), l.iter().map(|x| x % 3).collect()],
            &[r.clone(), r.iter().map(|x| x % 3).collect()],
            "hash",
        );
    }

    #[test]
    fn large_unsorted_index_never_chooses_unbounded_hash() {
        let right: Vec<_> = (0..(HASH_ROWS + 23))
            .map(|i| (i * 17 % 101) as i64)
            .collect();
        let left: Vec<_> = (0..64).map(|i| (i * 23 % 101) as i64).collect();
        verify(&[left], &[right], "sortedProbe");
    }

    #[test]
    fn probe_cache_limit_does_not_change_pairs() {
        let left: Vec<_> = (0..(CACHE_ROWS + 13))
            .map(|i| ((i % 3) as i64).to_le_bytes())
            .collect();
        let right = [2i64.to_le_bytes(), 1i64.to_le_bytes()];
        let actual = pairs(&[&left], &[&right], |_| Ok(())).unwrap();
        assert_eq!(actual.algorithm, "hash");
        let expected: Vec<_> = left
            .iter()
            .enumerate()
            .filter_map(|(i, v)| match i64::from_le_bytes(*v) {
                1 => Some(((i as i64).to_le_bytes(), 1i64.to_le_bytes())),
                2 => Some(((i as i64).to_le_bytes(), 0i64.to_le_bytes())),
                _ => None,
            })
            .collect();
        let (a, b): (Vec<_>, Vec<_>) = expected.into_iter().unzip();
        assert_eq!(actual.left, a);
        assert_eq!(actual.right, b);
    }

    #[test]
    fn malformed_inputs_are_errors() {
        let a = cells(&[vec![1, 2], vec![3]]);
        let a: Vec<_> = a.iter().map(Vec::as_slice).collect();
        let b = cells(&[vec![1]]);
        let b: Vec<_> = b.iter().map(Vec::as_slice).collect();
        assert_eq!(
            pairs(&a, &b, |_| Ok(())).unwrap_err(),
            "join key columns differ in length"
        );
        assert_eq!(
            pairs(&[], &b, |_| Ok(())).unwrap_err(),
            "expected at least one join key column"
        );
        assert_eq!(
            pairs(&b, &[&[], &[]], |_| Ok(())).unwrap_err(),
            "join key arity differs"
        );
    }

    #[test]
    fn result_budget_preflight_and_cooperative_stop() {
        let left = vec![0i64.to_le_bytes(); 128];
        let right = vec![0i64.to_le_bytes(); 512];
        let result = pairs(&[&left], &[&right], |bytes| {
            if bytes > 1024 {
                Err("test allowance".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err(), "test allowance");
        let calls = std::cell::Cell::new(0);
        let result = pairs(&[&left], &[&right], |_| {
            calls.set(calls.get() + 1);
            if calls.get() > 6 {
                Err("cancelled".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err(), "cancelled");
    }
}
