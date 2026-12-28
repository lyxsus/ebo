//! Row-aligned graph vector kernels with deterministic f64 CPU accumulation.
//! Serving kernels using f32 need independent accuracy and ranking tolerances.

use std::{cmp::Ordering, collections::BinaryHeap};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VectorError {
    Shape,
    InvalidRow,
    InvalidOption,
    NonFinite,
    LimitExceeded,
    Allocation,
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
pub struct VectorLimits {
    pub max_rows: usize,
    pub max_components: usize,
    pub max_top_k: usize,
    pub max_scan_components: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum CosineScale {
    Raw,
    /// Map [-1, 1] linearly into [0, 1].
    UnitInterval,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbor {
    pub id: u32,
    pub score: f64,
}

#[derive(PartialEq)]
struct HeapNeighbor(Neighbor);

impl Eq for HeapNeighbor {}

impl Ord for HeapNeighbor {
    fn cmp(&self, other: &Self) -> Ordering {
        // Only finite scores with canonical zero enter the heap. Worst sorts first.
        other
            .0
            .score
            .total_cmp(&self.0.score)
            .then(self.0.id.cmp(&other.0.id))
    }
}

impl PartialOrd for HeapNeighbor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy)]
struct Norm {
    scale: f64,
    scaled_length: f64,
}

impl Norm {
    fn checked(row: &[f64]) -> Result<Option<Self>, VectorError> {
        let mut scale = 0.0_f64;
        for &value in row {
            if !value.is_finite() {
                return Err(VectorError::NonFinite);
            }
            scale = scale.max(value.abs());
        }
        if scale == 0.0 {
            return Ok(None);
        }
        let squared: f64 = row.iter().map(|v| (v / scale).powi(2)).sum();
        Ok(Some(Self {
            scale,
            scaled_length: squared.sqrt(),
        }))
    }

    fn unit(self, value: f64) -> f64 {
        (value / self.scale) / self.scaled_length
    }
}

fn reserve<T>(count: usize) -> Result<Vec<T>, VectorError> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|_| VectorError::Allocation)?;
    Ok(result)
}

/// Rows are contiguous. Strictly increasing caller IDs make identity unique
/// without a second index. A false presence bit makes its row opaque, including
/// any padding values. Present nonfinite values fail construction.
pub struct DenseVectors<'a> {
    ids: &'a [u32],
    values: &'a [f64],
    width: usize,
    present: Option<&'a [bool]>,
    norms: Vec<Option<Norm>>,
    limits: VectorLimits,
}

impl<'a> DenseVectors<'a> {
    /// Exact norm payload, including slots for missing and zero rows.
    pub fn norm_bytes(rows: usize) -> Result<usize, VectorError> {
        rows.checked_mul(size_of::<Option<Norm>>())
            .ok_or(VectorError::LimitExceeded)
    }

    /// Owned buffer capacity in bytes. Inputs are borrowed.
    pub fn allocated_bytes(&self) -> usize {
        self.norms.capacity() * size_of::<Option<Norm>>()
    }

    /// Peak requested scan payload, including the output while the heap is live.
    /// Excludes resident norms and allocator overhead.
    pub fn top_k_scratch_bytes(rows: usize, k: usize) -> Result<usize, VectorError> {
        k.min(rows.saturating_sub(1))
            .checked_mul(size_of::<HeapNeighbor>() + size_of::<Neighbor>())
            .ok_or(VectorError::LimitExceeded)
    }

    pub fn new(
        ids: &'a [u32],
        values: &'a [f64],
        width: usize,
        present: Option<&'a [bool]>,
        limits: VectorLimits,
    ) -> Result<Self, VectorError> {
        let components = ids
            .len()
            .checked_mul(width)
            .ok_or(VectorError::LimitExceeded)?;
        if ids.len() > limits.max_rows
            || width > limits.max_components
            || components > limits.max_components
        {
            return Err(VectorError::LimitExceeded);
        }
        if width == 0
            || values.len() != components
            || present.is_some_and(|mask| mask.len() != ids.len())
            || ids.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(VectorError::Shape);
        }
        let mut norms = reserve(ids.len())?;
        for (index, row) in values.chunks_exact(width).enumerate() {
            norms.push(if present.is_none_or(|mask| mask[index]) {
                Norm::checked(row)?
            } else {
                None
            });
        }
        Ok(Self {
            ids,
            values,
            width,
            present,
            norms,
            limits,
        })
    }

    fn row(&self, index: usize) -> &[f64] {
        let start = index * self.width;
        &self.values[start..start + self.width]
    }

    /// Exhaustive single-query scan, retaining at most k neighbors. Missing
    /// and zero vectors have undefined cosine and are skipped. The query
    /// itself is excluded. Eligibility is aligned to the target rows.
    /// Sorting always uses raw cosine, with lower IDs winning ties.
    pub fn exact_top_k(
        &self,
        query_id: u32,
        eligible: Option<&[bool]>,
        k: usize,
        tile_rows: usize,
        scale: CosineScale,
    ) -> Result<Vec<Neighbor>, VectorError> {
        self.exact_top_k_cancellable(query_id, eligible, k, tile_rows, scale, &|| false)
    }

    /// Poll even on skipped rows, within wide dot products and during ranking.
    /// Cancellation discards the entire partial result.
    pub fn exact_top_k_cancellable(
        &self,
        query_id: u32,
        eligible: Option<&[bool]>,
        k: usize,
        tile_rows: usize,
        scale: CosineScale,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Neighbor>, VectorError> {
        if tile_rows == 0 {
            return Err(VectorError::InvalidOption);
        }
        if eligible.is_some_and(|mask| mask.len() != self.ids.len()) {
            return Err(VectorError::Shape);
        }
        if k > self.limits.max_top_k {
            return Err(VectorError::LimitExceeded);
        }
        let query = self
            .ids
            .binary_search(&query_id)
            .map_err(|_| VectorError::InvalidRow)?;
        check_cancelled(cancelled)?;
        let Some(query_norm) = self.norms[query] else {
            return Ok(Vec::new());
        };
        let capacity = k.min(self.ids.len() - 1);
        if capacity == 0 {
            return Ok(Vec::new());
        }
        if self.values.len() > self.limits.max_scan_components {
            return Err(VectorError::LimitExceeded);
        }
        let query_row = self.row(query);
        let mut best = BinaryHeap::from(reserve(capacity)?);
        for start in (0..self.ids.len()).step_by(tile_rows) {
            let end = start.saturating_add(tile_rows).min(self.ids.len());
            for index in start..end {
                check_cancelled(cancelled)?;
                let Some(norm) = self.norms[index] else {
                    continue;
                };
                if index == query || eligible.is_some_and(|mask| !mask[index]) {
                    continue;
                }
                let score = cosine(query_row, query_norm, self.row(index), norm, cancelled)?;
                let candidate = HeapNeighbor(Neighbor {
                    id: self.ids[index],
                    score,
                });
                if best.len() < capacity {
                    best.push(candidate);
                } else if let Some(mut worst) = best.peek_mut() {
                    if candidate < *worst {
                        *worst = candidate;
                    }
                }
            }
        }
        check_cancelled(cancelled)?;
        let mut ranked = reserve(best.len())?;
        // Pop worst first so large heaps remain interruptible during sorting.
        while let Some(HeapNeighbor(mut neighbor)) = best.pop() {
            check_cancelled(cancelled)?;
            if matches!(scale, CosineScale::UnitInterval) {
                neighbor.score = (neighbor.score + 1.0) * 0.5;
            }
            ranked.push(neighbor);
        }
        for i in 0..ranked.len() / 2 {
            check_cancelled(cancelled)?;
            let opposite = ranked.len() - 1 - i;
            ranked.swap(i, opposite);
        }
        Ok(ranked)
    }
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<(), VectorError> {
    if cancelled() {
        Err(VectorError::Cancelled)
    } else {
        Ok(())
    }
}

fn cosine(
    left: &[f64],
    left_norm: Norm,
    right: &[f64],
    right_norm: Norm,
    cancelled: &dyn Fn() -> bool,
) -> Result<f64, VectorError> {
    let mut dot = 0.0_f64;
    // Keep the original component order across polling boundaries.
    for (xs, ys) in left.chunks(1024).zip(right.chunks(1024)) {
        for (&a, &b) in xs.iter().zip(ys) {
            dot += left_norm.unit(a) * right_norm.unit(b);
        }
        check_cancelled(cancelled)?;
    }
    // Canonicalize signed zero for deterministic ties.
    Ok(if dot == 0.0 {
        0.0
    } else {
        dot.clamp(-1.0, 1.0)
    })
}

fn check_pair(left: &[f64], right: &[f64], max_width: usize) -> Result<(), VectorError> {
    if left.is_empty() || left.len() != right.len() {
        return Err(VectorError::Shape);
    }
    if left.len() > max_width {
        return Err(VectorError::LimitExceeded);
    }
    Ok(())
}

pub fn exact_cosine(
    left: &[f64],
    right: &[f64],
    max_width: usize,
) -> Result<Option<f64>, VectorError> {
    check_pair(left, right, max_width)?;
    let left_norm = Norm::checked(left)?;
    let right_norm = Norm::checked(right)?;
    left_norm
        .zip(right_norm)
        .map(|(a, b)| cosine(left, a, right, b, &|| false))
        .transpose()
}

/// Return the unit vector, or None for a zero vector.
pub fn l2_normalize(row: &[f64], max_width: usize) -> Result<Option<Vec<f64>>, VectorError> {
    check_pair(row, row, max_width)?;
    let Some(norm) = Norm::checked(row)? else {
        return Ok(None);
    };
    let mut unit = reserve(row.len())?;
    unit.extend(row.iter().map(|&value| norm.unit(value)));
    Ok(Some(unit))
}

#[derive(Debug, PartialEq)]
pub struct Centroid {
    pub support: usize,
    /// None for no contributors. A present zero mean yields a zero vector.
    pub normalized: Option<Vec<f64>>,
}

/// L2-normalize the arithmetic centroid of the selected present rows.
/// Repeated IDs and present zeros count toward support. Missing rows are
/// omitted. An ID outside the view is an error.
pub fn l2_centroid(
    vectors: &DenseVectors<'_>,
    selected_ids: &[u32],
) -> Result<Centroid, VectorError> {
    if selected_ids.len() > vectors.limits.max_rows
        || selected_ids
            .len()
            .checked_mul(vectors.width)
            .is_none_or(|work| work > vectors.limits.max_scan_components)
    {
        return Err(VectorError::LimitExceeded);
    }
    let index = |id: &u32| {
        vectors
            .ids
            .binary_search(id)
            .map_err(|_| VectorError::InvalidRow)
    };
    let mut support = 0;
    let mut scale = 0.0_f64;
    for id in selected_ids {
        let row = index(id)?;
        if vectors.present.is_none_or(|mask| mask[row]) {
            support += 1;
            if let Some(norm) = vectors.norms[row] {
                scale = scale.max(norm.scale);
            }
        }
    }
    if support == 0 {
        return Ok(Centroid {
            support,
            normalized: None,
        });
    }
    let mut sum = reserve(vectors.width)?;
    sum.resize(vectors.width, 0.0_f64);
    if scale > 0.0 {
        let mut corrections = reserve(vectors.width)?;
        corrections.resize(vectors.width, 0.0);
        // Shared scaling avoids overflow. Neumaier compensation retains
        // small terms through cancellation in caller order.
        for id in selected_ids {
            let row = index(id)?;
            if vectors.norms[row].is_some() {
                for ((total, correction), value) in
                    sum.iter_mut().zip(&mut corrections).zip(vectors.row(row))
                {
                    let term = value / scale;
                    let next = *total + term;
                    *correction += if total.abs() >= term.abs() {
                        (*total - next) + term
                    } else {
                        (term - next) + *total
                    };
                    *total = next;
                }
            }
        }
        for (total, correction) in sum.iter_mut().zip(corrections) {
            *total += correction;
        }
        // The positive mean divisor cancels in normalization.
        if let Some(norm) = Norm::checked(&sum)? {
            for value in &mut sum {
                *value = norm.unit(*value);
            }
        }
    }
    Ok(Centroid {
        support,
        normalized: Some(sum),
    })
}

/// Componentwise multiplication. Nonfinite inputs or products are errors.
pub fn hadamard(left: &[f64], right: &[f64], max_width: usize) -> Result<Vec<f64>, VectorError> {
    check_pair(left, right, max_width)?;
    let mut output = reserve(left.len())?;
    for (&a, &b) in left.iter().zip(right) {
        let product = a * b;
        if !product.is_finite() {
            return Err(VectorError::NonFinite);
        }
        output.push(product);
    }
    Ok(output)
}

/// Euclidean distance, using hypot to avoid intermediate squared overflow.
pub fn l2_distance(left: &[f64], right: &[f64], max_width: usize) -> Result<f64, VectorError> {
    check_pair(left, right, max_width)?;
    let mut distance = 0.0_f64;
    for (&a, &b) in left.iter().zip(right) {
        let difference = a - b;
        if !difference.is_finite() {
            return Err(VectorError::NonFinite);
        }
        distance = distance.hypot(difference);
    }
    if !distance.is_finite() {
        return Err(VectorError::NonFinite);
    }
    Ok(distance)
}

/// Signed componentwise difference, left minus right. Nonfinite inputs or
/// differences are errors.
pub fn difference(left: &[f64], right: &[f64], max_width: usize) -> Result<Vec<f64>, VectorError> {
    check_pair(left, right, max_width)?;
    let mut output = reserve(left.len())?;
    for (&a, &b) in left.iter().zip(right) {
        let delta = a - b;
        if !delta.is_finite() {
            return Err(VectorError::NonFinite);
        }
        output.push(delta);
    }
    Ok(output)
}
