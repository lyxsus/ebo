//! Seeded, weighted sparse graph embeddings over a caller-owned CSR projection.

use crate::tensor::sparse_graph::{Csr, Reduction, SparseError, Weights};
use std::mem::size_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Snapshot {
    /// Caller-assigned identity of the immutable projection and local ID order.
    pub graph_revision: u64,
    /// Caller-assigned identity of the immutable feature block, when present.
    pub feature_revision: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub enum Distribution {
    /// Uniform samples in [-1, 1).
    UniformSigned,
    /// Equiprobable -1 and +1.
    Rademacher,
}

#[derive(Clone, Copy, Debug)]
pub struct Seed {
    pub value: u64,
    pub distribution: Distribution,
    pub scale: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Features<'a> {
    /// Dense row-major block in the projection's local ID order and output width.
    pub values: &'a [f64],
    pub coefficient: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Problem<'a> {
    /// Square CSR. Rows pull from outgoing neighbors. Supply reciprocal weighted
    /// edges for an undirected projection. Explicit loops are used as supplied.
    pub graph: Csr<'a>,
    pub snapshot: Snapshot,
    pub width: usize,
    pub seed: Seed,
    pub features: Option<Features<'a>>,
    /// First coefficient weights hop zero. Every following coefficient weights
    /// another propagation of the previous hop, even across zero coefficients.
    pub coefficients: &'a [f64],
    /// WeightedMean divides by the sum of outgoing weights. Empty and zero-mass
    /// rows propagate zeros. Every hop consumes a dense, zero-filled block.
    /// A zero from an isolated neighbor still counts toward the next hop’s
    /// weight denominator. Sum permits signed weights.
    pub reduction: Reduction,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_bytes: usize,
    /// Caps coefficient, block-cell, row, and edge-feature work units for the
    /// whole embedding. Each hop is charged for every structural edge.
    pub max_work: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    F64,
    F32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execution {
    CpuF64,
    DeviceF32 { fallback_to_cpu: bool },
}

#[derive(Debug)]
pub struct Embedding {
    pub snapshot: Snapshot,
    pub rows: usize,
    pub width: usize,
    pub precision: Precision,
    /// Device f32 results are widened exactly for transport in this buffer.
    pub values: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Options,
    Bytes,
    Work,
    DeviceUnavailable,
    DeviceFailed,
    Sparse(SparseError),
}

impl From<SparseError> for Error {
    fn from(error: SparseError) -> Self {
        Self::Sparse(error)
    }
}

/// A device owns the entire hop loop, so intermediate blocks can stay resident.
/// Use revision IDs only within the caller's identity scope and bind cached
/// buffers to the corresponding immutable inputs. Implementations must enforce
/// limits against their own peak buffer bytes (including staging and readback)
/// and work before dispatch. Round the unscaled output of `sample` to f32,
/// execute in f32, and widen completed cells to f64.
/// Report unrepresentable inputs or nonfinite arithmetic as errors.
pub trait DeviceExecutor {
    /// Return DeviceUnavailable before dispatch if this operation is unsupported.
    /// Other errors are returned to the caller even when fallback is enabled.
    fn execute_f32(&self, problem: Problem<'_>, limits: Limits) -> Result<Vec<f64>, Error>;
}

/// Compute H0 = seed + feature coefficient × features, H(k+1) = A Hk
/// with the chosen row reduction, and return the weighted sum of the hops.
/// No pairwise node matrix is constructed. CPU accumulation is ordered f64.
pub fn embed(
    problem: Problem<'_>,
    limits: Limits,
    execution: Execution,
    device: Option<&dyn DeviceExecutor>,
) -> Result<Embedding, Error> {
    let (cells, edge_features) = validate(problem, limits)?;
    if cells == 0 {
        return Ok(result(problem, Precision::F64, Vec::new()));
    }
    if let Execution::DeviceF32 { fallback_to_cpu } = execution {
        let attempt = device
            .ok_or(Error::DeviceUnavailable)
            .and_then(|executor| executor.execute_f32(problem, limits));
        match attempt {
            Ok(values)
                if values.len() == cells
                    && values
                        .iter()
                        .all(|&v| v.is_finite() && f64::from(v as f32) == v) =>
            {
                return Ok(result(problem, Precision::F32, values));
            }
            Ok(_) => return Err(Error::DeviceFailed),
            Err(Error::DeviceUnavailable) if fallback_to_cpu => {}
            Err(error) => return Err(error),
        }
    }
    cpu(problem, limits, cells, edge_features)
}

fn result(problem: Problem<'_>, precision: Precision, values: Vec<f64>) -> Embedding {
    Embedding {
        snapshot: problem.snapshot,
        rows: problem.graph.rows(),
        width: problem.width,
        precision,
        values,
    }
}

fn validate(problem: Problem<'_>, limits: Limits) -> Result<(usize, usize), Error> {
    let rows = problem.graph.rows();
    if problem.graph.columns() != rows
        || problem.width == 0
        || problem.coefficients.is_empty()
        || !problem.seed.scale.is_finite()
        || problem.seed.scale < 0.0
        || problem.features.is_some() != problem.snapshot.feature_revision.is_some()
    {
        return Err(Error::Options);
    }
    let cells = product(rows, problem.width, Error::Bytes)?;
    if product(cells, size_of::<f64>(), Error::Bytes)? > limits.max_bytes {
        return Err(Error::Bytes);
    }
    let hops = problem.coefficients.len() - 1;
    let row_work = if hops == 0 { 0 } else { rows };
    let block_work = product(cells, problem.coefficients.len(), Error::Work)?;
    let mut work = add(row_work, block_work, Error::Work)?;
    work = add(work, problem.coefficients.len(), Error::Work)?;
    let edge_features = if hops == 0 {
        0
    } else {
        product(
            problem.graph.topology().destinations().len(),
            problem.width,
            Error::Work,
        )?
    };
    work = add(
        work,
        product(edge_features, hops, Error::Work)?,
        Error::Work,
    )?;
    if work > limits.max_work {
        return Err(Error::Work);
    }
    if problem.coefficients.iter().any(|x| !x.is_finite())
        || problem.features.is_some_and(|features| {
            features.values.len() != cells
                || !features.coefficient.is_finite()
                || features.values.iter().any(|x| !x.is_finite())
        })
    {
        return Err(Error::Options);
    }
    if hops != 0
        && problem.reduction == Reduction::WeightedMean
        && matches!(problem.graph.weights(), Weights::Dense(weights) if weights.iter().any(|&w| w < 0.0))
    {
        return Err(SparseError::Weight.into());
    }
    Ok((cells, edge_features))
}

fn cpu(
    problem: Problem<'_>,
    limits: Limits,
    cells: usize,
    edge_features: usize,
) -> Result<Embedding, Error> {
    let (first, hops) = problem.coefficients.split_first().ok_or(Error::Options)?;
    let block = product(cells, size_of::<f64>(), Error::Bytes)?;
    // During propagation, two live f64 blocks and the CSR output coexist.
    let propagation_bytes = if hops.is_empty() {
        0
    } else {
        let live = product(block, 2, Error::Bytes)?;
        let output = add(
            block,
            product(cells, size_of::<bool>(), Error::Bytes)?,
            Error::Bytes,
        )?;
        let scratch = if problem.reduction == Reduction::WeightedMean {
            product(problem.width, size_of::<f64>(), Error::Bytes)?
        } else {
            0
        };
        let remaining = limits.max_bytes.checked_sub(live).ok_or(Error::Bytes)?;
        if add(output, scratch, Error::Bytes)? > remaining {
            return Err(Error::Bytes);
        }
        remaining
    };

    let mut state = capacity(cells)?;
    let mut seed = problem.seed.value;
    for index in 0..cells {
        let sample = sample(&mut seed, problem.seed.distribution) * problem.seed.scale;
        let feature = problem.features.map_or(0.0, |features| {
            features.coefficient * features.values[index]
        });
        state.push(finite(sample + feature)?);
    }
    if hops.is_empty() {
        for value in &mut state {
            *value = finite(*first * *value)?;
        }
        return Ok(result(problem, Precision::F64, state));
    }

    let mut values = capacity(cells)?;
    for &value in &state {
        values.push(finite(*first * value)?);
    }
    for &coefficient in hops {
        // Keep the zero-filled values and discard the CSR presence mask.
        state = problem
            .graph
            .propagate(
                &state,
                None,
                problem.width,
                problem.reduction,
                propagation_bytes,
                edge_features,
            )?
            .values;
        for (value, &next) in values.iter_mut().zip(&state) {
            *value = finite(*value + coefficient * next)?;
        }
    }
    Ok(result(problem, Precision::F64, values))
}

/// Draw one unscaled sample. Initialize the state from `Seed::value` and
/// advance once per dense cell in row-major order.
pub fn sample(seed: &mut u64, distribution: Distribution) -> f64 {
    // SplitMix64, advancing once per cell in row-major order.
    *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut bits = *seed;
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
    bits ^= bits >> 31;
    match distribution {
        Distribution::UniformSigned => (bits >> 11) as f64 * (1.0 / (1_u64 << 52) as f64) - 1.0,
        Distribution::Rademacher => {
            if bits >> 63 == 0 {
                -1.0
            } else {
                1.0
            }
        }
    }
}

fn capacity(cells: usize) -> Result<Vec<f64>, Error> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(cells)
        .map_err(|_| SparseError::Allocation)?;
    Ok(values)
}

fn finite(value: f64) -> Result<f64, Error> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(SparseError::Overflow.into())
    }
}

fn product(a: usize, b: usize, error: Error) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(error)
}

fn add(a: usize, b: usize, error: Error) -> Result<usize, Error> {
    a.checked_add(b).ok_or(error)
}
