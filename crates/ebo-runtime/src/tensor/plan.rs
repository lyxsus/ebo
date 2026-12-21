//! Conservative admission followed by deterministic work estimates.
//! Only compare() times alternatives. Ordinary evaluation never benchmarks.
use super::{Algebra, Relation, Result, err, kernels, limit};
use std::{collections::HashMap, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    Reference,
    Indexed,
    Sparse,
    Bitset,
    Dense,
}
const KERNELS: [Kernel; 5] = [
    Kernel::Reference,
    Kernel::Indexed,
    Kernel::Sparse,
    Kernel::Bitset,
    Kernel::Dense,
];
const MAX_WORK: u64 = 1 << 26;
const MAX_BYTES: u64 = 128 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Original relation semantics. Do not assume a reordering law.
    ReferenceOnly,
    /// Built-in exact Boolean and checked nonnegative arithmetic.
    Exact,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub kernel: Kernel,
    pub law: &'static str,
    pub refused: Option<&'static str>,
    pub selected: bool,
    pub work: u64,
    pub layout_bytes: u64,
    pub transfer_bytes: u64,
    pub measured_ns: Vec<u64>,
}

pub struct Comparison {
    pub output: Relation,
    pub repetitions: usize,
    pub checked: usize,
}

impl Relation {
    pub fn candidates(
        &self,
        right: &Self,
        algebra: Algebra,
        permission: Permission,
    ) -> Result<Vec<Candidate>> {
        self.compatible(right, algebra)?;
        let (m, k) = self.dimensions();
        let n = right.dimensions().1;
        let (m, k, n) = (m as u64, k as u64, n as u64);
        let (a, b) = (self.cells.len() as u64, right.cells.len() as u64);
        let mut degrees = HashMap::new();
        for &(j, _) in right.cells.keys() {
            *degrees.entry(j).or_insert(0u64) += 1;
        }
        let hits: u64 = self
            .cells
            .keys()
            .map(|(_, j)| degrees.get(j).copied().unwrap_or_default())
            .sum();
        let binary = self
            .cells
            .values()
            .chain(right.cells.values())
            .all(|&v| v == 1);
        let words = k.div_ceil(64);
        let mut plans = Vec::new();
        for kernel in KERNELS {
            let (law, work, layout_bytes) = match kernel {
                Kernel::Reference => ("enumerate all matching pairs", a * b + a + b, 16 * (a + b)),
                Kernel::Indexed => (
                    "lookup by identical shared key",
                    a * (1 + u64::from(b.checked_ilog2().unwrap_or(0))) + hits * 3,
                    16 * (a + b),
                ),
                Kernel::Sparse => (
                    "distribute exact sums over shared coordinates",
                    a + b + k + hits * 2,
                    16 * (a + b) + 8 * (k + 1),
                ),
                Kernel::Bitset => (
                    "binary support intersection and population count",
                    a + b + (m + n) * words + m * n * (words + 1),
                    8 * words * (m + n),
                ),
                Kernel::Dense => (
                    "zero annihilation and exact finite sums",
                    a + b + m * n * (k + 1),
                    8 * (m * k + k * n),
                ),
            };
            let refused = if kernel != Kernel::Reference && permission == Permission::ReferenceOnly
            {
                Some("no evidence authorizing a change of plan")
            } else if algebra == Algebra::Provenance
                && matches!(kernel, Kernel::Bitset | Kernel::Dense)
            {
                Some("kernel erases path witnesses")
            } else if kernel == Kernel::Bitset && !binary {
                Some("bitsets require unit input weights")
            } else if work > MAX_WORK {
                Some("work exceeds the per-kernel budget")
            } else if layout_bytes > MAX_BYTES {
                Some("layout exceeds 128 MiB")
            } else {
                None
            };
            plans.push(Candidate {
                kernel,
                law,
                refused,
                work,
                layout_bytes,
                transfer_bytes: 0,
                selected: false,
                measured_ns: vec![],
            });
        }
        let best = plans
            .iter_mut()
            .filter(|p| p.refused.is_none())
            .min_by_key(|p| (p.work, p.layout_bytes))
            .ok_or_else(|| limit("no legal kernel within budget. Narrow the axes"))?;
        best.selected = true;
        Ok(plans)
    }

    pub fn contract(&self, right: &Self, algebra: Algebra, permission: Permission) -> Result<Self> {
        let plans = self.candidates(right, algebra, permission)?;
        let kernel = plans.iter().find(|p| p.selected).unwrap().kernel;
        let mut result = kernels::execute(self, right, algebra, kernel)?;
        result.plan = plans;
        Ok(result)
    }

    /// Each run includes format construction, contraction and materialization.
    /// Compare values and the shared RDF key of every provenance contribution.
    pub fn compare(
        &self,
        right: &Self,
        algebra: Algebra,
        repetitions: usize,
    ) -> Result<Comparison> {
        if !(1..=32).contains(&repetitions) {
            return Err(err("expected 1 to 32 measured repetitions"));
        }
        let mut plans = self.candidates(right, algebra, Permission::Exact)?;
        if plans[0].refused.is_some() {
            return Err(limit("comparison requires a feasible reference"));
        }
        let reference = kernels::execute(self, right, algebra, Kernel::Reference)?;
        let mut selected = None;
        let mut checked = 0;
        for plan in plans.iter_mut().filter(|p| p.refused.is_none()) {
            for _ in 0..repetitions {
                let t = Instant::now();
                let out = kernels::execute(self, right, algebra, plan.kernel)?;
                plan.measured_ns
                    .push(t.elapsed().as_nanos().min(u64::MAX as u128) as u64);
                if out.cells != reference.cells || !same_paths(&out, &reference) {
                    return Err(err(format!(
                        "kernel {:?} differs from reference",
                        plan.kernel
                    )));
                }
                checked += 1;
                if plan.selected {
                    selected = Some(out);
                }
            }
        }
        let mut output = selected.unwrap();
        output.plan = plans;
        Ok(Comparison {
            output,
            repetitions,
            checked,
        })
    }
}

pub(super) fn same_paths(a: &Relation, b: &Relation) -> bool {
    a.paths.len() == b.paths.len()
        && a.paths.iter().all(|(cell, paths)| {
            b.paths.get(cell).is_some_and(|expected| {
                paths.len() == expected.len()
                    && paths.iter().zip(expected).all(|(p, q)| {
                        p.via == q.via
                            && p.left.roots() == q.left.roots()
                            && p.right.roots() == q.right.roots()
                    })
            })
        })
}
