//! Finite keyed relations. Inputs have an explicit zero and one ordered
//! identity for each coordinate. A physical kernel cannot change either.
mod kernels;
mod lower;
mod numeric;
mod placement;
mod plan;
pub mod sparse_graph;
mod verify;
use crate::{
    Ground,
    exact::Number,
    reason::{Fault, Trace},
    view::View,
};
pub use numeric::{DotCheck, Float, LinearOp, Precision};
pub use placement::Placement;
pub use plan::{Candidate, Comparison, Kernel, Permission};
use std::collections::{BTreeMap, BTreeSet};
pub use verify::verify_counts;

type Result<T> = std::result::Result<T, Fault>;
type Cell = (usize, usize);
type Cells = BTreeMap<Cell, u64>;
const LIMIT: usize = 1 << 20;
fn err(s: impl Into<String>) -> Fault {
    Fault::new("A001", s)
}
fn limit(s: impl Into<String>) -> Fault {
    Fault::new("A002", s)
}
fn overflow() -> Fault {
    limit("exact natural arithmetic exceeds u64")
}

#[derive(Clone, Debug)]
struct Scope(std::sync::Arc<()>);
impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Scope {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Axis {
    scope: Option<Scope>,
    space: String,
    keys: Vec<Ground>,
    snapshot: String,
}
impl Axis {
    pub fn new(
        space: impl Into<String>,
        keys: Vec<Ground>,
        snapshot: impl Into<String>,
    ) -> Result<Self> {
        let axis = Self {
            scope: None,
            space: space.into(),
            keys,
            snapshot: snapshot.into(),
        };
        if axis.keys.len() > LIMIT {
            return Err(limit("axis exceeds 1048576 keys"));
        }
        if axis.space.is_empty()
            || axis.snapshot.is_empty()
            || axis.keys.iter().collect::<BTreeSet<_>>().len() != axis.keys.len()
        {
            return Err(err("an axis requires a space, snapshot and distinct keys"));
        }
        Ok(axis)
    }
    /// A graph-scoped axis also checks snapshot instance identity. The
    /// human-readable label alone cannot alias an independently loaded graph.
    pub fn in_view(mut self, view: &View) -> Result<Self> {
        let scope = Scope(view.axis_identity());
        if self.snapshot != view.identity() || self.scope.as_ref().is_some_and(|s| s != &scope) {
            return Err(err("axis snapshot mismatch"));
        }
        self.scope = Some(scope);
        Ok(self)
    }
    /// An unscoped axis never establishes graph identity, even when its
    /// printable label is identical to the requested view.
    pub(crate) fn belongs_to(&self, view: &View) -> bool {
        self.snapshot == view.identity()
            && self
                .scope
                .as_ref()
                .is_some_and(|s| std::sync::Arc::ptr_eq(&s.0, &view.axis_identity()))
    }
    pub(crate) fn for_keys(&self, keys: Vec<Ground>) -> Result<Self> {
        let mut axis = Self::new(self.space(), keys, self.snapshot())?;
        axis.scope = self.scope.clone();
        Ok(axis)
    }
    pub fn space(&self) -> &str {
        &self.space
    }
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
    pub fn keys(&self) -> &[Ground] {
        &self.keys
    }
    pub(crate) fn permutation(&self, target: &Self) -> Result<Vec<usize>> {
        if self.snapshot != target.snapshot || self.scope != target.scope {
            return Err(err("axis snapshot mismatch"));
        }
        if self.space != target.space {
            return Err(err("axis space mismatch"));
        }
        if self.keys.len() != target.keys.len() {
            return Err(err("axis lengths differ"));
        }
        let map: BTreeMap<_, _> = self.keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
        target
            .keys
            .iter()
            .map(|key| {
                map.get(key)
                    .copied()
                    .ok_or_else(|| err(format!("missing axis key {}", key.text())))
            })
            .collect()
    }
    fn require(&self, target: &Self) -> Result<()> {
        if self != target {
            self.permutation(target)?;
            return Err(err("axis key order differs. Align the keys explicitly"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keyed {
    axis: Axis,
    values: Vec<Number>,
}
impl Keyed {
    pub fn new(axis: Axis, values: Vec<Number>) -> Result<Self> {
        if axis.keys.len() != values.len() {
            return Err(err("expected one value per key"));
        }
        Ok(Self { axis, values })
    }
    pub fn axis(&self) -> &Axis {
        &self.axis
    }
    pub fn values(&self) -> &[Number] {
        &self.values
    }
    pub fn align(&self, axis: &Axis) -> Result<Self> {
        let order = self.axis.permutation(axis)?;
        Self::new(
            axis.clone(),
            order.into_iter().map(|i| self.values[i].clone()).collect(),
        )
    }
    pub fn dot(&self, other: &Self) -> Result<Number> {
        self.axis.require(&other.axis)?;
        dot(&self.values, &other.values)
    }
}

pub fn dot(left: &[Number], right: &[Number]) -> Result<Number> {
    if left.len() != right.len() {
        return Err(err("dot product length mismatch"));
    }
    let mut total = crate::exact::integer(0);
    for (x, y) in left.iter().zip(right) {
        total = crate::exact::checked(
            total + crate::exact::checked(x * y).map_err(|e| limit(e.message))?,
        )
        .map_err(|e| limit(e.message))?;
    }
    Ok(total)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algebra {
    Boolean,
    Natural,
    Provenance,
}

#[derive(Clone, Debug)]
pub struct Path {
    pub via: Ground,
    pub left: Trace,
    pub right: Trace,
}

/// Only nonzeros are stored. A vector has no column axis.
#[derive(Clone, Debug)]
pub struct Relation {
    rows: Axis,
    columns: Option<Axis>,
    algebra: Algebra,
    cells: Cells,
    incidence: Option<BTreeMap<Cell, Trace>>,
    paths: BTreeMap<Cell, Vec<Path>>,
    plan: Vec<Candidate>,
}
impl Relation {
    pub fn new(
        rows: Axis,
        columns: Option<Axis>,
        algebra: Algebra,
        entries: impl IntoIterator<Item = (Cell, u64)>,
    ) -> Result<Self> {
        if columns
            .as_ref()
            .is_some_and(|c| c.snapshot != rows.snapshot || c.scope != rows.scope)
        {
            return Err(err("matrix axes belong to different snapshots"));
        }
        if algebra == Algebra::Provenance {
            return Err(err("provenance requires grounded RDF inputs"));
        }
        let mut out = Self {
            rows,
            columns,
            algebra,
            cells: Cells::new(),
            incidence: None,
            paths: BTreeMap::new(),
            plan: vec![],
        };
        let (m, n) = out.dimensions();
        for ((i, j), v) in entries {
            if i >= m
                || j >= n
                || v == 0
                || (algebra == Algebra::Boolean && v != 1)
                || out.cells.insert((i, j), v).is_some()
            {
                return Err(err(
                    "expected unique, bounded nonzero coordinates with weights in the selected algebra",
                ));
            }
            if out.cells.len() > LIMIT {
                return Err(limit("too many nonzero entries"));
            }
        }
        Ok(out)
    }

    pub fn incidence(view: &View, predicate: &str, rows: Axis, columns: Axis) -> Result<Self> {
        if rows.snapshot != view.identity() || columns.snapshot != view.identity() {
            return Err(err("incidence axes must belong to the selected snapshot"));
        }
        let mut tensor = Self::new(
            rows.in_view(view)?,
            Some(columns.in_view(view)?),
            Algebra::Boolean,
            [],
        )?;
        let index: BTreeMap<_, _> = tensor
            .columns
            .as_ref()
            .unwrap()
            .keys
            .iter()
            .enumerate()
            .map(|(j, k)| (k, j))
            .collect();
        let mut proofs = BTreeMap::new();
        for (i, subject) in tensor.rows.keys.iter().enumerate() {
            for (id, fact) in view.edges(Some(subject), predicate, None) {
                if let Some(&j) = index.get(&fact.triple[2]) {
                    tensor.cells.insert((i, j), 1);
                    proofs.insert((i, j), view.trace(vec![id]));
                    if tensor.cells.len() > LIMIT {
                        return Err(limit("too many incidence entries"));
                    }
                }
            }
        }
        tensor.incidence = Some(proofs);
        Ok(tensor)
    }
    pub fn equivalent(&self, other: &Self) -> bool {
        self.rows == other.rows
            && self.columns == other.columns
            && self.algebra == other.algebra
            && self.cells == other.cells
            && plan::same_paths(self, other)
    }
    pub fn rows(&self) -> &Axis {
        &self.rows
    }
    pub fn columns(&self) -> Option<&Axis> {
        self.columns.as_ref()
    }
    pub fn algebra(&self) -> Algebra {
        self.algebra
    }
    pub fn dimensions(&self) -> (usize, usize) {
        (
            self.rows.keys.len(),
            self.columns.as_ref().map_or(1, |c| c.keys.len()),
        )
    }
    pub fn entries(&self) -> &BTreeMap<(usize, usize), u64> {
        &self.cells
    }
    pub fn paths(&self) -> &BTreeMap<(usize, usize), Vec<Path>> {
        &self.paths
    }
    pub fn plan(&self) -> &[Candidate] {
        &self.plan
    }
    pub fn get(&self, i: usize, j: usize) -> Option<u64> {
        let (m, n) = self.dimensions();
        (i < m && j < n).then(|| self.cells.get(&(i, j)).copied().unwrap_or_default())
    }
    pub fn transpose(&self) -> Result<Self> {
        let columns = self
            .columns
            .as_ref()
            .ok_or_else(|| err("transpose requires two axes"))?;
        let mut t = self.clone();
        t.rows = columns.clone();
        t.columns = Some(self.rows.clone());
        t.cells = self.cells.iter().map(|(&(i, j), &x)| ((j, i), x)).collect();
        t.incidence = self.incidence.as_ref().map(|entries| {
            entries
                .iter()
                .map(|(&(i, j), x)| ((j, i), x.clone()))
                .collect()
        });
        t.paths = self
            .paths
            .iter()
            .map(|(&(i, j), xs)| ((j, i), xs.clone()))
            .collect();
        t.plan.clear();
        Ok(t)
    }
    pub fn align(&self, target: &Axis) -> Result<Self> {
        let indices = self.rows.permutation(target)?;
        let mut dest = vec![0; indices.len()];
        for (j, i) in indices.into_iter().enumerate() {
            dest[i] = j;
        }
        let mut out = self.clone();
        out.rows = target.clone();
        out.cells = self
            .cells
            .iter()
            .map(|(&(i, j), &v)| ((dest[i], j), v))
            .collect();
        out.incidence = self.incidence.as_ref().map(|m| {
            m.iter()
                .map(|(&(i, j), t)| ((dest[i], j), t.clone()))
                .collect()
        });
        out.paths = self
            .paths
            .iter()
            .map(|(&(i, j), t)| ((dest[i], j), t.clone()))
            .collect();
        out.plan.clear();
        Ok(out)
    }
    pub fn as_natural(&self) -> Result<Self> {
        if self.algebra != Algebra::Boolean {
            return Err(err("asNat expects Boolean input"));
        }
        let mut next = self.clone();
        next.algebra = Algebra::Natural;
        next.plan.clear();
        Ok(next)
    }
    /// Existentially eliminate the named second axis before contraction.
    pub fn any_over(&self, axis: &Axis) -> Result<Self> {
        if self.algebra != Algebra::Boolean {
            return Err(err("anyOver requires Boolean incidence"));
        }
        self.columns
            .as_ref()
            .ok_or_else(|| err("anyOver expects a matrix"))?
            .require(axis)?;
        let present: BTreeSet<_> = self.cells.keys().map(|&(i, _)| i).collect();
        Self::new(
            self.rows.clone(),
            None,
            Algebra::Boolean,
            present.into_iter().map(|i| ((i, 0), 1)),
        )
    }
    pub fn row_sums(&self) -> Result<Vec<u64>> {
        if self.algebra != Algebra::Natural {
            return Err(err("rowSums expects Natural counts"));
        }
        let mut sums = vec![0u64; self.rows.keys.len()];
        for (&(i, _), v) in &self.cells {
            sums[i] = sums[i].checked_add(*v).ok_or_else(overflow)?;
        }
        Ok(sums)
    }

    pub(crate) fn compatible(&self, right: &Self, algebra: Algebra) -> Result<()> {
        self.columns
            .as_ref()
            .ok_or_else(|| err("expected a matrix on the left"))?
            .require(&right.rows)?;
        match algebra {
            Algebra::Natural
                if self.algebra != Algebra::Provenance && right.algebra != Algebra::Provenance =>
            {
                Ok(())
            }
            Algebra::Boolean if self.algebra == algebra && right.algebra == algebra => Ok(()),
            Algebra::Provenance if self.incidence.is_some() && right.incidence.is_some() => Ok(()),
            _ => Err(err(
                "incompatible element algebras or missing RDF provenance",
            )),
        }
    }
}

#[derive(Default)]
pub struct DeviceSession {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    inputs: crate::neural::device::Resident,
}
impl DeviceSession {
    pub fn writes(&self) -> usize {
        #[cfg(all(feature = "metal", target_os = "macos"))]
        {
            self.inputs.writes
        }
        #[cfg(not(all(feature = "metal", target_os = "macos")))]
        {
            0
        }
    }
    /// A sum of at most 2^20 products of zeros and ones is exact in binary32.
    pub fn metal_counts(
        &mut self,
        a: &[u32],
        b: &[u32],
        k: usize,
    ) -> std::result::Result<Vec<u32>, String> {
        if k == 0
            || a.is_empty()
            || b.is_empty()
            || !a.len().is_multiple_of(k)
            || !b.len().is_multiple_of(k)
            || a.len() > LIMIT
            || b.len() > LIMIT
            || (a.len() / k).saturating_mul(b.len() / k) > LIMIT
            || a.iter().chain(b).any(|&v| v > 1)
        {
            return Err("invalid binary matrix".into());
        }
        #[cfg(all(feature = "metal", target_os = "macos"))]
        {
            let cast = |x: &[u32]| x.iter().map(|&v| v as f32).collect::<Vec<_>>();
            let mut out = vec![0.; (a.len() / k) * (b.len() / k)];
            crate::neural::device::dense_impl(
                &cast(a),
                &cast(b),
                &mut out,
                k,
                false,
                Some(&mut self.inputs),
            )?;
            out.into_iter()
                .map(|v| {
                    if v.is_finite() && v >= 0. && v <= k as f32 && v.fract() == 0. {
                        Ok(v as u32)
                    } else {
                        Err("invalid Metal count".into())
                    }
                })
                .collect()
        }
        #[cfg(not(all(feature = "metal", target_os = "macos")))]
        Err(crate::neural::device::metal_unavailable("Metal requires macOS").into())
    }
}
pub fn metal_counts(a: &[u32], b: &[u32], k: usize) -> std::result::Result<Vec<u32>, String> {
    DeviceSession::default().metal_counts(a, b, k)
}
