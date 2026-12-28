//! Resident Float32 CSR propagation. Register under the macOS Metal gate.
//! Callers retain the Float64 inputs for fallback and exact decisions.
use crate::tensor::sparse_graph::{Csr, Reduction, Weights};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue,
    MTLCompileOptions, MTLComputeCommandEncoder, MTLComputePipelineState,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLResourceOptions, MTLSize,
};
use std::{
    cell::Cell,
    fmt,
    ptr::NonNull,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

type Object<T> = Retained<ProtocolObject<T>>;
type Buffer = Object<dyn MTLBuffer>;
type Result<T> = std::result::Result<T, SparseMetalError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SparseMetalError {
    /// Reject malformed input or an incompatible binding.
    Invalid(&'static str),
    /// Auto dispatch may retry from the original Float64 inputs and CPU limits.
    /// Explicit Metal dispatch should surface the error.
    RetryCpu(String),
    /// Stop the operation, including any automatic fallback.
    Cancelled,
}

impl fmt::Display for SparseMetalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::RetryCpu(reason) => f.write_str(reason),
            Self::Cancelled => f.write_str("sparse propagation cancelled"),
        }
    }
}

impl std::error::Error for SparseMetalError {}

impl From<&str> for SparseMetalError {
    fn from(reason: &str) -> Self {
        Self::RetryCpu(reason.into())
    }
}

impl From<String> for SparseMetalError {
    fn from(reason: String) -> Self {
        Self::RetryCpu(reason)
    }
}

struct Reservation {
    owner: Rc<Cell<usize>>,
    bytes: usize,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.owner.set(self.owner.get() - self.bytes);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Aggregate live resident payload bytes plus the current operation’s
    /// staging or scratch. Excludes caller-owned data and allocator overhead.
    pub bytes: usize,
    /// Upper bound on output cells plus edge visits per dispatch.
    pub work: usize,
    /// Upper bound on sequential edge visits by any single GPU thread.
    pub row_degree: usize,
}

pub struct SparseMetal {
    device: Object<dyn MTLDevice>,
    queue: Object<dyn MTLCommandQueue>,
    kernel: Object<dyn MTLComputePipelineState>,
    owner: Rc<Cell<usize>>,
    limits: Limits,
}

pub struct ResidentGraph {
    revision: String,
    rows: usize,
    columns: usize,
    edges: usize,
    max_degree: usize,
    negative: bool,
    offsets: Buffer,
    destinations: Buffer,
    weights: Buffer,
    reservation: Reservation,
}

pub struct ResidentFeatures {
    graph_revision: String,
    revision: String,
    rows: usize,
    width: usize,
    values: Buffer,
    present: Buffer,
    reservation: Reservation,
}

impl ResidentFeatures {
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

pub struct Readback {
    pub values: Vec<f32>,
    pub present: Vec<bool>,
}

#[derive(Debug)]
pub struct HopTiming {
    /// Output allocation, encoding, submission, wait and scalar status check.
    pub total: Duration,
    /// Commit through completion, including queue wait.
    pub submit_and_wait: Duration,
}

impl SparseMetal {
    pub fn new(limits: Limits) -> Result<Self> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let queue = device.newCommandQueue().ok_or("no Metal command queue")?;
        let options = MTLCompileOptions::new();
        #[allow(deprecated)]
        options.setFastMathEnabled(false);
        let source = NSString::from_str(include_str!("graph_sparse.metal"));
        let library = device
            .newLibraryWithSource_options_error(&source, Some(&options))
            .map_err(|e| format!("Metal sparse library: {e}"))?;
        let function = library
            .newFunctionWithName(&NSString::from_str("ebo_sparse_propagate"))
            .ok_or("missing sparse propagation kernel")?;
        let kernel = device
            .newComputePipelineStateWithFunction_error(&function)
            .map_err(|e| format!("Metal sparse pipeline: {e}"))?;
        Ok(Self {
            device,
            queue,
            kernel,
            owner: Rc::new(Cell::new(0)),
            limits,
        })
    }

    pub fn upload_graph(&self, revision: &str, csr: Csr<'_>) -> Result<(ResidentGraph, Duration)> {
        let start = Instant::now();
        require_revision(revision)?;
        let rows = csr.rows();
        let columns = csr.columns();
        let offset_count = rows.checked_add(1).ok_or("offset count overflow")?;
        word(offset_count)?;
        word(columns)?;
        self.budget(&[offset_count, offset_count])?;
        let mut edges = 0u64;
        let mut max_degree = 0;
        for row in 0..rows {
            let degree = csr.row(word(row)?).map_err(|e| e.to_string())?.degree();
            max_degree = max_degree.max(degree);
            edges = edges
                .checked_add(degree as u64)
                .ok_or("edge count overflow")?;
        }
        let edges = u32::try_from(edges).map_err(|_| "CSR offsets exceed Metal UInt32")? as usize;
        self.budget(&[offset_count, edges, edges, offset_count, edges, edges])?;
        let mut offsets = staging(offset_count)?;
        let mut destinations = staging(edges)?;
        let mut weights = staging(edges)?;
        let mut negative = false;
        offsets.push(0);
        for row in 0..rows {
            let row = csr.row(word(row)?).map_err(|e| e.to_string())?;
            destinations.extend_from_slice(row.destinations);
            match row.weights {
                Weights::Unit => weights.resize(destinations.len(), 1.0f32.to_bits()),
                Weights::Dense(row_weights) => {
                    for &weight in row_weights {
                        negative |= weight < 0.0;
                        weights.push(float_word(weight)?);
                    }
                }
            }
            offsets.push(word(destinations.len())?);
        }
        Ok((
            ResidentGraph {
                revision: revision.into(),
                rows,
                columns,
                edges,
                max_degree,
                negative,
                offsets: self.upload(&offsets)?,
                destinations: self.upload(&destinations)?,
                weights: self.upload(&weights)?,
                reservation: self.reserve(&[offset_count, edges, edges])?,
            },
            start.elapsed(),
        ))
    }

    pub fn upload_features(
        &self,
        graph_revision: &str,
        revision: &str,
        rows: usize,
        width: usize,
        values: &[f64],
        present: Option<&[bool]>,
    ) -> Result<(ResidentFeatures, Duration)> {
        let start = Instant::now();
        require_revision(graph_revision)?;
        require_revision(revision)?;
        let count = cells(rows, width)?;
        if values.len() != count || present.is_some_and(|mask| mask.len() != count) {
            return Err(SparseMetalError::Invalid(
                "incompatible sparse feature shape",
            ));
        }
        self.budget(&[count, count, count, count])?;
        let mut uploaded = staging(count)?;
        let mut mask = staging(count)?;
        for (index, &value) in values.iter().enumerate() {
            let valid = present.is_none_or(|mask| mask[index]);
            if valid && !value.is_finite() {
                return Err(SparseMetalError::Invalid("present features must be finite"));
            }
            uploaded.push(if valid { float_word(value)? } else { 0 });
            mask.push(u32::from(valid));
        }
        Ok((
            ResidentFeatures {
                graph_revision: graph_revision.into(),
                revision: revision.into(),
                rows,
                width,
                values: self.upload(&uploaded)?,
                present: self.upload(&mask)?,
                reservation: self.reserve(&[count, count])?,
            },
            start.elapsed(),
        ))
    }

    /// Dispatch one hop in canonical destination order. Only a scalar
    /// arithmetic error flag is inspected on the host between hops.
    pub fn hop(
        &self,
        graph: &ResidentGraph,
        input: &ResidentFeatures,
        output_revision: &str,
        reduction: Reduction,
    ) -> Result<(ResidentFeatures, HopTiming)> {
        self.hop_cancellable(graph, input, output_revision, reduction, None)
    }

    /// Check cancellation before dispatch and before publishing the next hop.
    /// Submitted Metal commands complete synchronously.
    pub fn hop_cancellable(
        &self,
        graph: &ResidentGraph,
        input: &ResidentFeatures,
        output_revision: &str,
        reduction: Reduction,
        cancellation: Option<&AtomicBool>,
    ) -> Result<(ResidentFeatures, HopTiming)> {
        let start = Instant::now();
        check_cancelled(cancellation)?;
        require_revision(output_revision)?;
        if !Rc::ptr_eq(&self.owner, &graph.reservation.owner)
            || !Rc::ptr_eq(&self.owner, &input.reservation.owner)
            || graph.revision != input.graph_revision
            || graph.columns != input.rows
        {
            return Err(SparseMetalError::Invalid(
                "sparse graph and features have incompatible bindings",
            ));
        }
        let mean = reduction == Reduction::WeightedMean;
        if mean && graph.negative {
            return Err(SparseMetalError::Invalid(
                "weighted mean requires nonnegative weights",
            ));
        }
        let count = cells(graph.rows, input.width)?;
        let work = graph
            .edges
            .checked_mul(input.width)
            .and_then(|n| n.checked_add(count))
            .ok_or("sparse work overflow")?;
        if work > self.limits.work || (count != 0 && graph.max_degree > self.limits.row_degree) {
            return Err("sparse dispatch exceeds work limits".into());
        }
        let scratch: &[_] = if count == 0 {
            &[count, count]
        } else {
            &[count, count, 1, 3]
        };
        self.budget(scratch)?;
        let output = ResidentFeatures {
            graph_revision: graph.revision.clone(),
            revision: output_revision.into(),
            rows: graph.rows,
            width: input.width,
            values: self.allocate(count)?,
            present: self.allocate(count)?,
            reservation: self.reserve(&[count, count])?,
        };
        let submit_and_wait = if count == 0 {
            Duration::ZERO
        } else {
            autoreleasepool(|_| -> Result<Duration> {
                let shape = self.upload(&[word(count)?, word(input.width)?, u32::from(mean)])?;
                let error = self.upload(&[0])?;
                let width = self
                    .kernel
                    .threadExecutionWidth()
                    .min(self.kernel.maxTotalThreadsPerThreadgroup())
                    .max(1);
                let groups = count.div_ceil(width);
                let last_thread = groups
                    .checked_mul(width)
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("sparse grid overflow")?;
                word(last_thread)?;
                let cb = self
                    .queue
                    .commandBuffer()
                    .ok_or("no Metal command buffer")?;
                let encoder = cb
                    .computeCommandEncoder()
                    .ok_or("no Metal sparse encoder")?;
                encoder.setComputePipelineState(&self.kernel);
                for (index, buffer) in [
                    &shape,
                    &graph.offsets,
                    &graph.destinations,
                    &graph.weights,
                    &input.values,
                    &input.present,
                    &output.values,
                    &output.present,
                    &error,
                ]
                .into_iter()
                .enumerate()
                {
                    // Bundled kernel uses exactly these validated buffers at offset zero.
                    unsafe { encoder.setBuffer_offset_atIndex(Some(buffer), 0, index) };
                }
                let size = |width| MTLSize {
                    width,
                    height: 1,
                    depth: 1,
                };
                encoder.dispatchThreadgroups_threadsPerThreadgroup(size(groups), size(width));
                encoder.endEncoding();
                let submitted = Instant::now();
                check_cancelled(cancellation)?;
                cb.commit();
                cb.waitUntilCompleted();
                check_cancelled(cancellation)?;
                let elapsed = submitted.elapsed();
                if cb.status() != MTLCommandBufferStatus::Completed {
                    return Err(format!("Metal sparse dispatch failed: {:?}", cb.error()).into());
                }
                // Shared buffer is initialized and GPU writes are complete.
                if unsafe { *error.contents().as_ptr().cast::<u32>() } != 0 {
                    return Err("nonfinite Float32 sparse propagation result".into());
                }
                Ok(elapsed)
            })?
        };
        check_cancelled(cancellation)?;
        Ok((
            output,
            HopTiming {
                total: start.elapsed(),
                submit_and_wait,
            },
        ))
    }

    pub fn readback(&self, input: &ResidentFeatures) -> Result<(Readback, Duration)> {
        let start = Instant::now();
        if !Rc::ptr_eq(&self.owner, &input.reservation.owner) {
            return Err(SparseMetalError::Invalid(
                "features belong to another Metal context",
            ));
        }
        let count = cells(input.rows, input.width)?;
        self.budget(&[count, count])?;
        let mut values = staging(count)?;
        let mut present = staging(count)?;
        // Every logical cell was uploaded or written by a completed hop.
        unsafe {
            let raw_values =
                std::slice::from_raw_parts(input.values.contents().as_ptr().cast::<f32>(), count);
            let raw_mask =
                std::slice::from_raw_parts(input.present.contents().as_ptr().cast::<u32>(), count);
            values.extend_from_slice(raw_values);
            present.extend(raw_mask.iter().map(|&word| word != 0));
        }
        Ok((Readback { values, present }, start.elapsed()))
    }

    pub fn resident_bytes(&self) -> usize {
        self.owner.get()
    }

    fn reserve(&self, lengths: &[usize]) -> Result<Reservation> {
        let bytes = self.budget(lengths)?;
        self.owner.set(self.owner.get() + bytes);
        Ok(Reservation {
            owner: self.owner.clone(),
            bytes,
        })
    }

    fn budget(&self, lengths: &[usize]) -> Result<usize> {
        admitted_bytes(
            lengths,
            self.device.maxBufferLength(),
            self.owner.get(),
            self.limits.bytes,
        )
    }

    fn allocate(&self, count: usize) -> Result<Buffer> {
        self.device
            .newBufferWithLength_options(
                buffer_bytes(count, self.device.maxBufferLength())?,
                MTLResourceOptions::StorageModeShared,
            )
            .ok_or_else(|| "Metal sparse allocation failed".into())
    }

    fn upload(&self, words: &[u32]) -> Result<Buffer> {
        let Some(first) = words.first() else {
            return self.allocate(0);
        };
        // The framework copies the initialized slice before returning.
        unsafe {
            self.device.newBufferWithBytes_length_options(
                NonNull::from(first).cast(),
                buffer_bytes(words.len(), self.device.maxBufferLength())?,
                MTLResourceOptions::StorageModeShared,
            )
        }
        .ok_or_else(|| "Metal sparse upload failed".into())
    }
}

fn require_revision(revision: &str) -> Result<()> {
    if revision.trim().is_empty() {
        return Err(SparseMetalError::Invalid(
            "sparse revisions must be nonempty",
        ));
    }
    Ok(())
}

fn check_cancelled(cancellation: Option<&AtomicBool>) -> Result<()> {
    if cancellation.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(SparseMetalError::Cancelled);
    }
    Ok(())
}

fn staging<T>(count: usize) -> Result<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| "sparse host allocation failed")?;
    Ok(values)
}

fn admitted_bytes(
    lengths: &[usize],
    max_buffer_bytes: usize,
    resident_bytes: usize,
    aggregate_limit: usize,
) -> Result<usize> {
    let bytes = lengths.iter().try_fold(0usize, |total, &len| {
        total
            .checked_add(buffer_bytes(len, max_buffer_bytes)?)
            .ok_or_else(|| SparseMetalError::from("sparse byte count overflow"))
    })?;
    let peak = resident_bytes
        .checked_add(bytes)
        .ok_or("sparse byte count overflow")?;
    if peak > aggregate_limit {
        return Err("sparse operation exceeds aggregate byte limit".into());
    }
    Ok(bytes)
}

fn buffer_bytes(count: usize, max_buffer_bytes: usize) -> Result<usize> {
    let bytes = count
        .max(1)
        .checked_mul(4)
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or("sparse buffer size overflow")?;
    if bytes > max_buffer_bytes {
        return Err("sparse buffer exceeds Metal device maximum buffer length".into());
    }
    Ok(bytes)
}

fn word(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| "sparse index exceeds Metal UInt32".into())
}

fn cells(rows: usize, width: usize) -> Result<usize> {
    word(rows)?;
    word(width)?;
    let count = rows
        .checked_mul(width)
        .ok_or("sparse cell count overflow")?;
    word(count)?;
    Ok(count)
}

fn float_word(value: f64) -> Result<u32> {
    let rounded = value as f32;
    // Preserve nonzero support and avoid backend-dependent input subnormal handling.
    if !rounded.is_finite() || (value != 0.0 && !rounded.is_normal()) {
        return Err("sparse input exceeds supported Float32 range".into());
    }
    Ok(rounded.to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_checks_device_and_aggregate_limits_without_allocating() {
        assert_eq!(admitted_bytes(&[0, 4], 16, 12, 32), Ok(20));
        assert_eq!(
            admitted_bytes(&[5], 16, 0, 64),
            Err(SparseMetalError::RetryCpu(
                "sparse buffer exceeds Metal device maximum buffer length".into()
            ))
        );
        assert_eq!(
            admitted_bytes(&[0, 4], 16, 13, 32),
            Err(SparseMetalError::RetryCpu(
                "sparse operation exceeds aggregate byte limit".into()
            ))
        );
        assert!(buffer_bytes(0, 3).is_err());
        assert!(buffer_bytes(usize::MAX, usize::MAX).is_err());
    }
}
