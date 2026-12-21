//! The dense-chain decision counts scalar multiplications. The faster
//! expression by this model can still take longer on a real device.
use super::{Algebra, Kernel, Permission, Relation, Result, err, kernels, limit};

pub struct Placement {
    pub direct_work: u64,
    pub cached_work: u64,
    pub cached: bool,
    pub refused: Option<&'static str>,
    pub outputs: Vec<Relation>,
}
fn bound(a: &Relation) -> u64 {
    a.cells.values().copied().max().unwrap_or(0)
}
fn dense_ok(left: &Relation, right: &Relation) -> Result<bool> {
    Ok(left
        .candidates(right, Algebra::Natural, Permission::Exact)?
        .iter()
        .any(|p| p.kernel == Kernel::Dense && p.refused.is_none()))
}
fn dense(a: &Relation, b: &Relation) -> Result<Relation> {
    if !dense_ok(a, b)? {
        return Err(limit("dense product exceeds admission budget"));
    }
    kernels::execute(a, b, Algebra::Natural, Kernel::Dense)
}

impl Relation {
    pub fn apply_many(
        &self,
        right: &Self,
        inputs: &[Self],
        permission: Permission,
    ) -> Result<Placement> {
        self.compatible(right, Algebra::Natural)?;
        if inputs.is_empty() || inputs.len() > 4096 {
            return Err(err("expected 1 to 4096 keyed vectors"));
        }
        for vector in inputs {
            right.compatible(vector, Algebra::Natural)?;
            if vector.columns.is_some() {
                return Err(err("expected rank-one inputs"));
            }
        }
        let (m, k) = self.dimensions();
        let n = right.dimensions().1;
        let (m, k, n, r) = (m as u64, k as u64, n as u64, inputs.len() as u64);
        let direct_work = r * (m * k + k * n);
        let cached_work = m * k * n + r * m * n;
        let (a, b, x) = (
            bound(self),
            bound(right),
            inputs.iter().map(bound).max().unwrap(),
        );
        // Both schedules must be defined, including their intermediates.
        let fits = |values: &[u64]| {
            values
                .iter()
                .try_fold(1u64, |p, v| p.checked_mul(*v))
                .is_some()
        };
        let refused = if permission != Permission::Exact {
            Some("no reassociation evidence")
        } else if !fits(&[a, b, k]) || !fits(&[b, x, n]) || !fits(&[a, b, x, k, n]) {
            Some("cannot establish that both schedules fit u64")
        } else if !dense_ok(self, right)? || m * n > super::LIMIT as u64 {
            Some("intermediate matrix exceeds budget")
        } else {
            None
        };
        let cached = refused.is_none() && cached_work < direct_work;
        if (if cached { cached_work } else { direct_work }) > 1 << 26 || r * m > super::LIMIT as u64
        {
            return Err(limit("batch exceeds dense work or output budget"));
        }
        let outputs = if cached {
            let matrix = dense(self, right)?;
            inputs
                .iter()
                .map(|v| dense(&matrix, v))
                .collect::<Result<_>>()?
        } else {
            inputs
                .iter()
                .map(|v| dense(self, &dense(right, v)?))
                .collect::<Result<_>>()?
        };
        Ok(Placement {
            direct_work,
            cached_work,
            cached,
            refused,
            outputs,
        })
    }
}
