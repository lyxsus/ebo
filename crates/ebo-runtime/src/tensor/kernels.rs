//! CPU implementations share axis checks, arithmetic limits and output
//! shape. Pairwise joins and the sparse kernel retain full provenance.
use super::{Algebra, Kernel, LIMIT, Path, Relation, Result, limit, overflow};
use std::collections::BTreeMap;

pub(super) fn execute(
    left: &Relation,
    right: &Relation,
    algebra: Algebra,
    kernel: Kernel,
) -> Result<Relation> {
    let mut result = Relation {
        rows: left.rows.clone(),
        columns: right.columns.clone(),
        algebra,
        cells: BTreeMap::new(),
        paths: BTreeMap::new(),
        incidence: None,
        plan: vec![],
    };
    let (m, k) = left.dimensions();
    let n = right.dimensions().1;
    let mut paths = 0;
    let mut contribute = |i: usize, h: usize, j: usize, a: u64, b: u64| -> Result<()> {
        let cell = result.cells.entry((i, j)).or_default();
        match algebra {
            Algebra::Boolean => *cell = 1,
            Algebra::Natural => *cell = madd(*cell, a, b)?,
            Algebra::Provenance => {
                paths += 1;
                if paths > LIMIT {
                    return Err(limit("too many path contributions"));
                }
                *cell += 1;
                result.paths.entry((i, j)).or_default().push(Path {
                    via: right.rows.keys[h].clone(),
                    left: left.incidence.as_ref().unwrap()[&(i, h)].clone(),
                    right: right.incidence.as_ref().unwrap()[&(h, j)].clone(),
                })
            }
        }
        bounded(&result)
    };
    match kernel {
        Kernel::Reference => {
            for (&(i, h), &a) in &left.cells {
                for (&(g, j), &b) in &right.cells {
                    if h == g {
                        contribute(i, h, j, a, b)?;
                    }
                }
            }
        }
        Kernel::Indexed => {
            for (&(i, h), &a) in &left.cells {
                for (&(_, j), &b) in right.cells.range((h, 0)..(h + 1, 0)) {
                    contribute(i, h, j, a, b)?;
                }
            }
        }
        Kernel::Sparse => {
            // CSR of the right operand. Iterate nonzeros only, in key order.
            let mut starts = vec![0usize; k + 1];
            let mut values = Vec::with_capacity(right.cells.len());
            for (&(h, j), &b) in &right.cells {
                starts[h + 1] += 1;
                values.push((j, b));
            }
            for h in 0..k {
                starts[h + 1] += starts[h];
            }
            for (&(i, h), &a) in &left.cells {
                for &(j, b) in &values[starts[h]..starts[h + 1]] {
                    contribute(i, h, j, a, b)?;
                }
            }
        }
        Kernel::Bitset => {
            let words = k.div_ceil(64);
            let mut a = vec![0u64; m * words];
            let mut b = vec![0u64; n * words];
            for &(i, h) in left.cells.keys() {
                a[i * words + h / 64] |= 1 << (h % 64);
            }
            for &(h, j) in right.cells.keys() {
                b[j * words + h / 64] |= 1 << (h % 64);
            }
            for i in 0..m {
                for j in 0..n {
                    let mut total = 0;
                    for w in 0..words {
                        let intersection = a[i * words + w] & b[j * words + w];
                        if algebra == Algebra::Boolean && intersection != 0 {
                            total = 1;
                            break;
                        }
                        total += u64::from(intersection.count_ones());
                    }
                    if total != 0 {
                        result.cells.insert((i, j), total);
                        bounded(&result)?;
                    }
                }
            }
        }
        Kernel::Dense => {
            let mut a = vec![0u64; m * k];
            let mut b = vec![0u64; n * k];
            for (&(i, h), &v) in &left.cells {
                a[i * k + h] = v;
            }
            for (&(h, j), &v) in &right.cells {
                b[j * k + h] = v;
            }
            for i in 0..m {
                for j in 0..n {
                    let mut cell = 0;
                    for h in 0..k {
                        let (x, y) = (a[i * k + h], b[j * k + h]);
                        if algebra == Algebra::Boolean {
                            if x != 0 && y != 0 {
                                cell = 1;
                                break;
                            }
                        } else {
                            cell = madd(cell, x, y)?;
                        }
                    }
                    if cell != 0 {
                        result.cells.insert((i, j), cell);
                        bounded(&result)?;
                    }
                }
            }
        }
    }
    Ok(result)
}

fn madd(c: u64, a: u64, b: u64) -> Result<u64> {
    a.checked_mul(b)
        .and_then(|x| c.checked_add(x))
        .ok_or_else(overflow)
}
fn bounded(result: &Relation) -> Result<()> {
    if result.cells.len() > LIMIT {
        return Err(limit("contraction result exceeds 1048576 entries"));
    }
    Ok(())
}
