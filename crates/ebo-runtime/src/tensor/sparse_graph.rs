//! Deterministic float64 CPU kernels over canonical weighted CSR.
//!
//! Row IDs identify sources and column IDs identify destinations. A row
//! aggregates the features of its outgoing neighbors. Callers own projection,
//! snapshot identity, edge deduplication and self-loop policy.

use std::{fmt, mem::size_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SparseError {
    Shape,
    Offsets,
    Index,
    DestinationOrder,
    Weight,
    MissingWeight,
    Feature,
    Overflow,
    Budget,
    WorkBudget,
    Allocation,
}

impl fmt::Display for SparseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shape => "incompatible sparse graph shape",
            Self::Offsets => "invalid CSR offsets",
            Self::Index => "local node ID out of bounds",
            Self::DestinationOrder => "CSR row destinations must be strictly increasing",
            Self::Weight => {
                "normalized propagation requires nonnegative weights and all weights must be finite"
            }
            Self::MissingWeight => "CSR edge weights must be present",
            Self::WorkBudget => "sparse graph propagation exceeds the edge-feature work budget",
            Self::Feature => "present features must be finite",
            Self::Overflow => "sparse graph size or arithmetic overflow",
            Self::Budget => "sparse graph allocation exceeds the byte budget",
            Self::Allocation => "failed to allocate sparse graph output",
        })
    }
}

impl std::error::Error for SparseError {}

#[derive(Clone, Copy, Debug)]
pub struct CsrTopology<'a> {
    columns: usize,
    offsets: &'a [u64],
    destinations: &'a [u32],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Weights<'a> {
    Unit,
    Dense(&'a [f64]),
}

#[derive(Clone, Copy, Debug)]
pub struct Csr<'a> {
    topology: CsrTopology<'a>,
    weights: Weights<'a>,
}

#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub destinations: &'a [u32],
    pub weights: Weights<'a>,
}

impl Row<'_> {
    /// Structural degree includes explicit zero-weight edges.
    pub fn degree(&self) -> usize {
        self.destinations.len()
    }

    pub fn weight_sum(&self) -> Result<f64, SparseError> {
        match self.weights {
            Weights::Unit => Ok(self.degree() as f64),
            Weights::Dense(weights) => weights
                .iter()
                .try_fold(0.0, |sum, &weight| finite(sum + weight)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct OwnedCsr {
    columns: usize,
    offsets: Vec<u64>,
    destinations: Vec<u32>,
    weights: Option<Vec<f64>>,
}

impl OwnedCsr {
    pub fn as_csr(&self) -> Csr<'_> {
        Csr {
            topology: CsrTopology {
                columns: self.columns,
                offsets: &self.offsets,
                destinations: &self.destinations,
            },
            weights: self
                .weights
                .as_deref()
                .map_or(Weights::Unit, Weights::Dense),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reduction {
    Sum,
    /// Divide each feature by the sum of its present neighbors' weights.
    WeightedMean,
}

#[derive(Clone, Debug)]
pub struct DenseOutput {
    /// Row-major. Missing cells carry a numeric zero.
    pub values: Vec<f64>,
    /// A cell is present when at least one nonzero-weight neighbor contributed.
    pub present: Vec<bool>,
}

impl<'a> CsrTopology<'a> {
    /// Validate a rectangular topology without allocating. Loops are legal.
    /// Duplicate and out-of-order destinations are rejected.
    pub fn new(
        columns: usize,
        offsets: &'a [u64],
        destinations: &'a [u32],
    ) -> Result<Self, SparseError> {
        let rows = offsets.len().checked_sub(1).ok_or(SparseError::Offsets)?;
        for count in [rows, columns] {
            if count != 0 && u32::try_from(count - 1).is_err() {
                return Err(SparseError::Shape);
            }
        }
        let edges = u64::try_from(destinations.len()).map_err(|_| SparseError::Overflow)?;
        if offsets[0] != 0 || offsets[rows] != edges {
            return Err(SparseError::Offsets);
        }
        for pair in offsets.windows(2) {
            if pair[0] > pair[1] || pair[1] > edges {
                return Err(SparseError::Offsets);
            }
            let row = &destinations[pair[0] as usize..pair[1] as usize];
            if row.windows(2).any(|ids| ids[0] >= ids[1]) {
                return Err(SparseError::DestinationOrder);
            }
        }
        if destinations.iter().any(|&id| id as usize >= columns) {
            return Err(SparseError::Index);
        }
        Ok(Self {
            columns,
            offsets,
            destinations,
        })
    }

    pub fn rows(&self) -> usize {
        self.offsets.len() - 1
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn offsets(&self) -> &'a [u64] {
        self.offsets
    }

    pub fn destinations(&self) -> &'a [u32] {
        self.destinations
    }

    /// Borrow the destinations associated with a local source ID.
    pub fn row(&self, source: u32) -> Result<&'a [u32], SparseError> {
        let source = source as usize;
        if source >= self.rows() {
            return Err(SparseError::Index);
        }
        Ok(&self.destinations[self.span(source)])
    }

    /// Attach explicit unit weights or one finite float64 weight per edge.
    pub fn with_weights(self, weights: Weights<'a>) -> Result<Csr<'a>, SparseError> {
        if let Weights::Dense(values) = weights {
            if values.len() != self.destinations.len() {
                return Err(SparseError::Shape);
            }
            if values.iter().any(|weight| !weight.is_finite()) {
                return Err(SparseError::Weight);
            }
        }
        Ok(Csr {
            topology: self,
            weights,
        })
    }

    /// Reject missing edge weights. Projection must resolve missing values
    /// explicitly before passing the graph to these kernels.
    pub fn with_masked_weights(
        self,
        values: &'a [f64],
        present: &[bool],
    ) -> Result<Csr<'a>, SparseError> {
        if values.len() != self.destinations.len() || present.len() != values.len() {
            return Err(SparseError::Shape);
        }
        if present.contains(&false) {
            return Err(SparseError::MissingWeight);
        }
        self.with_weights(Weights::Dense(values))
    }

    fn span(&self, source: usize) -> std::ops::Range<usize> {
        self.offsets[source] as usize..self.offsets[source + 1] as usize
    }
}

impl<'a> Csr<'a> {
    /// Validate a topology and its dense weights without allocating.
    pub fn new(
        columns: usize,
        offsets: &'a [u64],
        destinations: &'a [u32],
        weights: &'a [f64],
    ) -> Result<Self, SparseError> {
        CsrTopology::new(columns, offsets, destinations)?.with_weights(Weights::Dense(weights))
    }

    pub fn topology(&self) -> CsrTopology<'a> {
        self.topology
    }

    pub fn weights(&self) -> Weights<'a> {
        self.weights
    }

    pub fn rows(&self) -> usize {
        self.topology.rows()
    }

    pub fn columns(&self) -> usize {
        self.topology.columns()
    }

    /// Gather one row without copying destinations or materializing unit weights.
    pub fn row(&self, source: u32) -> Result<Row<'a>, SparseError> {
        let source = source as usize;
        if source >= self.rows() {
            return Err(SparseError::Index);
        }
        Ok(self.row_at(source))
    }

    fn row_at(&self, source: usize) -> Row<'a> {
        let span = self.topology.span(source);
        let weights = match self.weights {
            Weights::Unit => Weights::Unit,
            Weights::Dense(weights) => Weights::Dense(&weights[span.clone()]),
        };
        Row {
            destinations: &self.topology.destinations[span],
            weights,
        }
    }

    /// Reverse orientation in O(rows + columns + edges), preserving each
    /// weight. The budget includes output payload and temporary cursors.
    pub fn transpose(&self, max_bytes: usize) -> Result<OwnedCsr, SparseError> {
        let offset_count = self.columns().checked_add(1).ok_or(SparseError::Overflow)?;
        let edges = self.topology.destinations.len();
        let dense = matches!(self.weights, Weights::Dense(_));
        budget(
            max_bytes,
            [
                bytes::<u64>(offset_count)?,
                bytes::<usize>(self.columns())?,
                bytes::<u32>(edges)?,
                bytes::<f64>(if dense { edges } else { 0 })?,
            ],
        )?;
        let mut offsets = filled(offset_count, 0u64)?;
        for &destination in self.topology.destinations {
            offsets[destination as usize + 1] += 1;
        }
        for column in 0..self.columns() {
            offsets[column + 1] += offsets[column];
        }
        let mut cursors = filled(self.columns(), 0usize)?;
        for (cursor, &offset) in cursors.iter_mut().zip(&offsets) {
            *cursor = offset as usize;
        }
        let mut destinations = filled(edges, 0u32)?;
        let mut weights = dense.then(|| filled(edges, 0.0)).transpose()?;
        for source in 0..self.rows() {
            let row = self.row_at(source);
            for (edge, &destination) in row.destinations.iter().enumerate() {
                let cursor = &mut cursors[destination as usize];
                destinations[*cursor] = source as u32;
                if let (Some(output), Weights::Dense(input)) = (&mut weights, row.weights) {
                    output[*cursor] = input[edge];
                }
                *cursor += 1;
            }
        }
        Ok(OwnedCsr {
            columns: self.rows(),
            offsets,
            destinations,
            weights,
        })
    }

    /// Multiply CSR by a row-major columns × width dense block. A same-shape
    /// mask is optional and marks individual present input cells. Masked
    /// payloads are ignored, including nonfinite placeholders. Unmasked
    /// payloads must be finite. Addition follows ascending destination ID,
    /// with separate float64 multiplication and addition. The byte budget
    /// covers output payloads and normalization scratch, excluding inputs.
    /// The work limit caps edges × width before skipping any weights or masks.
    pub fn propagate(
        &self,
        features: &[f64],
        present: Option<&[bool]>,
        width: usize,
        reduction: Reduction,
        max_bytes: usize,
        max_edge_features: usize,
    ) -> Result<DenseOutput, SparseError> {
        let input_len = area(self.columns(), width)?;
        let output_len = area(self.rows(), width)?;
        if area(self.topology.destinations.len(), width)? > max_edge_features {
            return Err(SparseError::WorkBudget);
        }
        if features.len() != input_len || present.is_some_and(|mask| mask.len() != input_len) {
            return Err(SparseError::Shape);
        }
        let normalize = reduction == Reduction::WeightedMean;
        let scratch = if normalize && output_len != 0 {
            width
        } else {
            0
        };
        budget(
            max_bytes,
            [
                bytes::<f64>(output_len)?,
                bytes::<bool>(output_len)?,
                bytes::<f64>(scratch)?,
            ],
        )?;
        if normalize
            && matches!(self.weights, Weights::Dense(weights) if weights.iter().any(|&weight| weight < 0.0))
        {
            return Err(SparseError::Weight);
        }
        for (index, value) in features.iter().enumerate() {
            if present.is_none_or(|mask| mask[index]) && !value.is_finite() {
                return Err(SparseError::Feature);
            }
        }
        let mut output = DenseOutput {
            values: filled(output_len, 0.0)?,
            present: filled(output_len, false)?,
        };
        if output_len == 0 {
            return Ok(output);
        }
        let mut divisor = filled(scratch, 0.0)?;
        for (source, (values, valid)) in output
            .values
            .chunks_exact_mut(width)
            .zip(output.present.chunks_exact_mut(width))
            .enumerate()
        {
            divisor.fill(0.0);
            let row = self.row_at(source);
            for (edge, &destination) in row.destinations.iter().enumerate() {
                let weight = match row.weights {
                    Weights::Unit => 1.0,
                    Weights::Dense(weights) => weights[edge],
                };
                if weight == 0.0 {
                    continue;
                }
                let start = destination as usize * width;
                for feature in 0..width {
                    let index = start + feature;
                    if present.is_some_and(|mask| !mask[index]) {
                        continue;
                    }
                    values[feature] = finite(values[feature] + weight * features[index])?;
                    valid[feature] = true;
                    if normalize {
                        divisor[feature] = finite(divisor[feature] + weight)?;
                    }
                }
            }
            for (value, &weight_sum) in values.iter_mut().zip(&divisor) {
                if weight_sum > 0.0 {
                    *value = finite(*value / weight_sum)?;
                }
            }
        }
        Ok(output)
    }
}

fn area(a: usize, b: usize) -> Result<usize, SparseError> {
    a.checked_mul(b).ok_or(SparseError::Overflow)
}

fn bytes<T>(len: usize) -> Result<usize, SparseError> {
    let bytes = area(len, size_of::<T>())?;
    if bytes > isize::MAX as usize {
        return Err(SparseError::Overflow);
    }
    Ok(bytes)
}

fn budget(max_bytes: usize, parts: impl IntoIterator<Item = usize>) -> Result<(), SparseError> {
    let total = parts.into_iter().try_fold(0usize, |sum, bytes| {
        sum.checked_add(bytes).ok_or(SparseError::Overflow)
    })?;
    if total > max_bytes {
        return Err(SparseError::Budget);
    }
    Ok(())
}

fn filled<T: Clone>(len: usize, value: T) -> Result<Vec<T>, SparseError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| SparseError::Allocation)?;
    out.resize(len, value);
    Ok(out)
}

fn finite(value: f64) -> Result<f64, SparseError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(SparseError::Overflow)
    }
}
