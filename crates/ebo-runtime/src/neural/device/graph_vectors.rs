//! Resident, exhaustive cosine shortlist for a single query. Inputs are f32;
//! accepted results are recomputed in f64 over those same input values.
//! Equivalence is to the exhaustive f64 CPU scan of f32 inputs widened
//! without loss. Use `Resident::upload_f64_exact` with original f64 data.
use std::time::{Duration, Instant};

const MAX_WIDTH: usize = 4096;
const MAX_TILE: usize = 128;
const MAX_K: usize = 64;
const BATCH_TILES: usize = 32;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Per-resident aggregate host and device payload bytes, including the
    /// peak scratch for upload or one query. Excludes caller-owned input,
    /// allocator/driver overhead, and other residents or concurrent queries.
    pub bytes: usize,
    /// Upper bound on dot components plus selection and merge comparisons.
    pub work: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Raw,
    UnitInterval,
}

#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    pub revision: &'a str,
    pub id: u32,
    pub eligible: Option<&'a [bool]>,
    pub k: usize,
    pub tile_rows: usize,
    /// Inclusive cutoff in the requested output scale.
    pub cutoff: Option<f64>,
    pub scale: Scale,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbor {
    pub id: u32,
    pub score: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    /// One-time host preparation, device setup and resident upload.
    pub upload: Duration,
    /// Per-query eligibility upload and device dispatch setup.
    pub query_upload: Duration,
    /// Command encoding, submission and synchronous device waits.
    pub kernel: Duration,
    pub readback: Duration,
    pub rerank: Duration,
    /// Per-query wall time, excluding one-time resident upload.
    pub end_to_end: Duration,
}

#[derive(Debug)]
pub struct SearchResult {
    pub neighbors: Vec<Neighbor>,
    pub timings: Timings,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fallback {
    Unavailable,
    Device(String),
    AmbiguousBoundary,
    /// Scan the original f64 values on CPU. A narrowed copy can change
    /// membership at a rank boundary or an inclusive score cutoff.
    SourcePrecisionLoss,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Shape,
    RevisionMismatch,
    UnknownQuery,
    NonFinite,
    InvalidOption,
    LimitExceeded,
    Allocation,
    /// The caller cancelled before dispatch or at a batch boundary.
    Cancelled,
    /// Retry with the exhaustive CPU backend using the same revision, input,
    /// mask, scale and inclusive cutoff. Invalid requests are separate errors.
    CpuRequired(Fallback),
}

pub struct Resident {
    revision: String,
    ids: Vec<u32>,
    valid: Vec<u32>,
    unit: Vec<f64>,
    width: usize,
    limits: Limits,
    resident_bytes: usize,
    upload: Duration,
    gpu: backend::Resident,
}

fn reserve<T>(n: usize) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|_| Error::Allocation)?;
    Ok(values)
}

fn product(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::LimitExceeded)
}

fn sum(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::LimitExceeded)
}

impl Resident {
    /// Upload a nonempty revision. The reference scan widens these f32 inputs
    /// to f64. Strictly increasing IDs span the embedding axis. Absent rows
    /// are opaque. Present nonfinite rows fail upload. Zero rows have undefined
    /// cosine.
    pub fn upload(
        revision: &str,
        ids: &[u32],
        values: &[f32],
        width: usize,
        present: Option<&[bool]>,
        limits: Limits,
    ) -> Result<Self, Error> {
        Self::prepare(revision, ids, values, width, present, limits)
    }

    /// Preserve original-f64 rank and cutoff semantics. Any inexact conversion
    /// of a present value routes the revision to the original-value CPU scan.
    /// This is conservative even for queries that would mask the affected row.
    pub fn upload_f64_exact(
        revision: &str,
        ids: &[u32],
        values: &[f64],
        width: usize,
        present: Option<&[bool]>,
        limits: Limits,
    ) -> Result<Self, Error> {
        Self::prepare(revision, ids, values, width, present, limits)
    }

    fn prepare<T: Copy + Into<f64>>(
        revision: &str,
        ids: &[u32],
        values: &[T],
        width: usize,
        present: Option<&[bool]>,
        limits: Limits,
    ) -> Result<Self, Error> {
        let start = Instant::now();
        if revision.is_empty()
            || width == 0
            || ids.is_empty()
            || present.is_some_and(|mask| mask.len() != ids.len())
        {
            return Err(Error::Shape);
        }
        let components = product(ids.len(), width)?;
        if values.len() != components || ids.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::Shape);
        }
        // Shader row and component offsets are uint. Leave headroom for the
        // final padded tile, which may extend past the last logical row.
        if width > MAX_WIDTH
            || components > (u32::MAX as usize - MAX_TILE)
            || components > limits.work
        {
            return Err(Error::LimitExceeded);
        }
        // Host f64 unit rows, IDs and validity, plus Metal f32 unit rows
        // and validity. Upload additionally stages one host f32 unit matrix.
        let resident_bytes = sum(
            sum(product(components, 12)?, product(ids.len(), 12)?)?,
            revision.len(),
        )?;
        if sum(resident_bytes, product(components, 4)?)? > limits.bytes {
            return Err(Error::LimitExceeded);
        }
        let mut unit = reserve(components)?;
        let mut normalized = reserve(components)?;
        let mut valid = reserve(ids.len())?;
        let mut source_precision_loss = false;
        for (index, row) in values.chunks_exact(width).enumerate() {
            let present = present.is_none_or(|mask| mask[index]);
            let mut scale = 0.0_f64;
            if present {
                for &value in row {
                    let value = value.into();
                    if !value.is_finite() {
                        return Err(Error::NonFinite);
                    }
                    source_precision_loss |= f64::from(value as f32) != value;
                    scale = scale.max(value.abs());
                }
            }
            let length = if scale > 0.0 {
                row.iter()
                    .map(|&value| (<T as Into<f64>>::into(value) / scale).powi(2))
                    .sum::<f64>()
                    .sqrt()
            } else {
                0.0
            };
            valid.push(u32::from(scale > 0.0));
            for &value in row {
                let value = if length > 0.0 {
                    (<T as Into<f64>>::into(value) / scale) / length
                } else {
                    0.0
                };
                unit.push(value);
                normalized.push(value as f32);
            }
        }

        if source_precision_loss {
            return Err(Error::CpuRequired(Fallback::SourcePrecisionLoss));
        }

        let mut owned_ids = reserve(ids.len())?;
        owned_ids.extend_from_slice(ids);
        let mut owned_revision = String::new();
        owned_revision
            .try_reserve_exact(revision.len())
            .map_err(|_| Error::Allocation)?;
        owned_revision.push_str(revision);
        let gpu = backend::Resident::new(&normalized, &valid)?;
        Ok(Self {
            revision: owned_revision,
            ids: owned_ids,
            valid,
            unit,
            width,
            limits,
            resident_bytes,
            upload: start.elapsed(),
            gpu,
        })
    }

    /// Host and Metal resident payload bytes for aggregate caller accounting.
    pub fn resident_payload_bytes(&self) -> usize {
        self.resident_bytes
    }

    pub fn search(&self, query: Query<'_>) -> Result<SearchResult, Error> {
        self.search_with_cancel(query, || false)
    }

    /// Poll before dispatch and at batch boundaries. Once submitted, a batch
    /// completes synchronously before cancellation is observed. Cancellation
    /// discards the partial shortlist and requires no CPU retry.
    pub fn search_with_cancel(
        &self,
        query: Query<'_>,
        cancelled: impl Fn() -> bool,
    ) -> Result<SearchResult, Error> {
        let start = Instant::now();
        if query.revision != self.revision {
            return Err(Error::RevisionMismatch);
        }
        if query.tile_rows == 0 || query.tile_rows > MAX_TILE {
            return Err(Error::InvalidOption);
        }
        if query.k > MAX_K {
            return Err(Error::LimitExceeded);
        }
        let minimum = if query.scale == Scale::Raw { -1.0 } else { 0.0 };
        if query
            .cutoff
            .is_some_and(|cutoff| !(minimum..=1.0).contains(&cutoff))
        {
            return Err(Error::InvalidOption);
        }
        if query
            .eligible
            .is_some_and(|mask| mask.len() != self.ids.len())
        {
            return Err(Error::Shape);
        }
        let index = self
            .ids
            .binary_search(&query.id)
            .map_err(|_| Error::UnknownQuery)?;
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let mut timings = Timings {
            upload: self.upload,
            ..Timings::default()
        };
        let keep = query.k.min(self.ids.len() - 1);
        let mut neighbors = Vec::new();
        if keep > 0 && self.valid[index] != 0 {
            let slots = keep + 1;
            let tiles = self.ids.len().div_ceil(query.tile_rows);
            let scratch_entries = product(slots, BATCH_TILES.min(tiles))?;
            let mask_words = query.eligible.map_or(1, <[bool]>::len);
            let query_bytes = sum(
                sum(product(mask_words, 8)?, product(scratch_entries, 8)?)?,
                sum(product(slots, 64)?, 128)?,
            )?;
            let work = sum(
                product(self.ids.len(), self.width + slots)?,
                sum(
                    product(product(tiles, slots)?, slots)?,
                    product(keep, self.width + keep)?,
                )?,
            )?;
            if sum(self.resident_bytes, query_bytes)? > self.limits.bytes || work > self.limits.work
            {
                return Err(Error::LimitExceeded);
            }
            let shortlist = self.gpu.scan(
                Scan {
                    rows: self.ids.len(),
                    width: self.width,
                    query: index,
                    slots,
                    tile_rows: query.tile_rows,
                    tiles,
                    eligible: query.eligible,
                },
                &mut timings,
                &cancelled,
            )?;
            let rerank = Instant::now();
            certify_boundary(&shortlist, keep, self.width)?;
            neighbors = reserve(keep)?;
            let source = &self.unit[index * self.width..][..self.width];
            for entry in shortlist.iter().take(keep) {
                let row = entry.row as usize;
                let target = &self.unit[row * self.width..][..self.width];
                let raw = source
                    .iter()
                    .zip(target)
                    .map(|(a, b)| a * b)
                    .sum::<f64>()
                    .clamp(-1.0, 1.0);
                neighbors.push(Neighbor {
                    id: self.ids[row],
                    score: raw + 0.0,
                });
            }
            neighbors.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
            for neighbor in &mut neighbors {
                if query.scale == Scale::UnitInterval {
                    neighbor.score = (neighbor.score + 1.0) * 0.5;
                }
            }
            neighbors.retain(|entry| query.cutoff.is_none_or(|cutoff| entry.score >= cutoff));
            timings.rerank = rerank.elapsed();
        }
        timings.end_to_end = start.elapsed();
        Ok(SearchResult { neighbors, timings })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Entry {
    row: u32,
    score: f32,
}

#[cfg_attr(
    not(all(feature = "metal", target_os = "macos")),
    allow(dead_code, reason = "the fallback backend never dispatches a scan")
)]
struct Scan<'a> {
    rows: usize,
    width: usize,
    query: usize,
    slots: usize,
    tile_rows: usize,
    tiles: usize,
    eligible: Option<&'a [bool]>,
}

fn certify_boundary(shortlist: &[Entry], keep: usize, width: usize) -> Result<(), Error> {
    // Unit vectors bound sum(abs(a_i*b_i)) near 1. Allow for input
    // rounding, sequential f32 FMA accumulation, and subnormal flushing.
    // The gap must cover the error on both sides of the shortlist boundary.
    let error = 8.0 * (width as f64 + 2.0) * 2_f64.powi(-24);
    if let Some(first_excluded) = shortlist.get(keep) {
        let gap = f64::from(shortlist[keep - 1].score) - f64::from(first_excluded.score);
        if gap <= 2.0 * error {
            return Err(Error::CpuRequired(Fallback::AmbiguousBoundary));
        }
    }
    Ok(())
}

#[cfg(not(all(feature = "metal", target_os = "macos")))]
mod backend {
    use super::*;

    pub(super) struct Resident;

    impl Resident {
        pub(super) fn new(_: &[f32], _: &[u32]) -> Result<Self, Error> {
            Err(Error::CpuRequired(Fallback::Unavailable))
        }

        pub(super) fn scan(
            &self,
            _job: Scan<'_>,
            _: &mut Timings,
            _: &dyn Fn() -> bool,
        ) -> Result<Vec<Entry>, Error> {
            Err(Error::CpuRequired(Fallback::Unavailable))
        }
    }
}

#[cfg(all(feature = "metal", target_os = "macos"))]
mod backend {
    use super::*;
    use objc2::{
        rc::{Retained, autoreleasepool},
        runtime::ProtocolObject,
    };
    use objc2_foundation::NSString;
    use objc2_metal::{
        MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue,
        MTLCompileOptions, MTLComputeCommandEncoder, MTLComputePipelineState,
        MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLResourceOptions,
        MTLSize,
    };
    use std::ptr::NonNull;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {}

    type Object<T> = Retained<ProtocolObject<T>>;
    type Buffer = Object<dyn MTLBuffer>;
    type Pipeline = Object<dyn MTLComputePipelineState>;

    pub(super) struct Resident {
        device: Object<dyn MTLDevice>,
        queue: Object<dyn MTLCommandQueue>,
        tiles: Pipeline,
        merge: Pipeline,
        unit: Buffer,
        valid: Buffer,
    }

    fn device_error(message: impl Into<String>) -> Error {
        Error::CpuRequired(Fallback::Device(message.into()))
    }

    fn upload<T>(device: &ProtocolObject<dyn MTLDevice>, values: &[T]) -> Result<Buffer, Error> {
        let bytes = std::mem::size_of_val(values);
        if bytes > device.maxBufferLength() {
            return Err(device_error("Metal upload exceeds device buffer limit"));
        }
        // SAFETY: each caller supplies a nonempty initialized f32 or u32 slice.
        // Metal synchronously copies the data from the borrowed pointer.
        unsafe {
            device.newBufferWithBytes_length_options(
                NonNull::from(&values[0]).cast(),
                bytes,
                MTLResourceOptions::StorageModeShared,
            )
        }
        .ok_or_else(|| device_error("Metal upload allocation failed"))
    }

    impl Resident {
        pub(super) fn new(unit: &[f32], valid: &[u32]) -> Result<Self, Error> {
            autoreleasepool(|_| {
                let device = MTLCreateSystemDefaultDevice()
                    .ok_or(Error::CpuRequired(Fallback::Unavailable))?;
                let queue = device
                    .newCommandQueue()
                    .ok_or_else(|| device_error("cannot create Metal queue"))?;
                let options = MTLCompileOptions::new();
                #[allow(deprecated)]
                options.setFastMathEnabled(false);
                let source = NSString::from_str(include_str!("graph_vectors.metal"));
                let library = device
                    .newLibraryWithSource_options_error(&source, Some(&options))
                    .map_err(|e| device_error(format!("Metal graph vectors library: {e}")))?;
                let kernel = |name: &str| -> Result<Pipeline, Error> {
                    let function = library
                        .newFunctionWithName(&NSString::from_str(name))
                        .ok_or_else(|| device_error(format!("missing Metal kernel {name}")))?;
                    device
                        .newComputePipelineStateWithFunction_error(&function)
                        .map_err(|e| device_error(format!("{name}: {e}")))
                };
                Ok(Self {
                    tiles: kernel("ebo_vector_tiles")?,
                    merge: kernel("ebo_vector_merge")?,
                    unit: upload(&device, unit)?,
                    valid: upload(&device, valid)?,
                    device,
                    queue,
                })
            })
        }

        pub(super) fn scan(
            &self,
            job: Scan<'_>,
            timings: &mut Timings,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<Vec<Entry>, Error> {
            let setup = Instant::now();
            let mask = if let Some(eligible) = job.eligible {
                let mut words = reserve(job.rows)?;
                words.extend(eligible.iter().copied().map(u32::from));
                upload(&self.device, &words)?
            } else {
                upload(&self.device, &[0_u32])?
            };
            let output = |entries| {
                let bytes = entries * std::mem::size_of::<Entry>();
                if bytes > self.device.maxBufferLength() {
                    return Err(device_error("Metal shortlist exceeds device buffer limit"));
                }
                self.device
                    .newBufferWithLength_options(bytes, MTLResourceOptions::StorageModeShared)
                    .ok_or_else(|| device_error("Metal shortlist allocation failed"))
            };
            let partial = output(job.tiles.min(BATCH_TILES) * job.slots)?;
            let best = output(job.slots)?;
            timings.query_upload = setup.elapsed();

            let kernel = Instant::now();
            let group_width = self
                .tiles
                .threadExecutionWidth()
                .min(self.tiles.maxTotalThreadsPerThreadgroup())
                .min(job.tile_rows);
            let size = |width| MTLSize {
                width,
                height: 1,
                depth: 1,
            };
            for first in (0..job.tiles).step_by(BATCH_TILES) {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                let count = BATCH_TILES.min(job.tiles - first);
                let params = [
                    job.rows as u32,
                    job.width as u32,
                    job.query as u32,
                    job.slots as u32,
                    job.tile_rows as u32,
                    first as u32,
                    count as u32,
                    u32::from(job.eligible.is_some()),
                ];
                autoreleasepool(|_| {
                    let commands = self
                        .queue
                        .commandBuffer()
                        .ok_or_else(|| device_error("missing Metal command buffer"))?;
                    let encode = |pipeline: &Pipeline, buffers: &[&Buffer], groups, lanes| {
                        let encoder = commands
                            .computeCommandEncoder()
                            .ok_or_else(|| device_error("missing Metal compute encoder"))?;
                        encoder.setComputePipelineState(pipeline);
                        // SAFETY: indices/layout match the bundled entry points.
                        // The encoder copies the inline params. Tracked buffer
                        // hazards order the tile writes before the merge reads.
                        unsafe {
                            for (slot, buffer) in buffers.iter().enumerate() {
                                encoder.setBuffer_offset_atIndex(Some(*buffer), 0, slot);
                            }
                            encoder.setBytes_length_atIndex(
                                NonNull::from(&params).cast(),
                                std::mem::size_of_val(&params),
                                buffers.len(),
                            );
                        }
                        encoder
                            .dispatchThreadgroups_threadsPerThreadgroup(size(groups), size(lanes));
                        encoder.endEncoding();
                        Ok(())
                    };
                    encode(
                        &self.tiles,
                        &[&self.unit, &self.valid, &mask, &partial],
                        count,
                        group_width,
                    )?;
                    encode(&self.merge, &[&partial, &best], 1, 1)?;
                    commands.commit();
                    commands.waitUntilCompleted();
                    if commands.status() != MTLCommandBufferStatus::Completed {
                        return Err(device_error(format!(
                            "Metal graph vectors command: {:?}",
                            commands.error()
                        )));
                    }
                    Ok(())
                })?;
            }
            if cancelled() {
                return Err(Error::Cancelled);
            }
            timings.kernel = kernel.elapsed();

            let readback = Instant::now();
            let mut shortlist = reserve(job.slots)?;
            // SAFETY: successful completion initialized every entry in the
            // shared result buffer and the device no longer uses it.
            let entries = unsafe {
                std::slice::from_raw_parts(best.contents().cast::<Entry>().as_ptr(), job.slots)
            };
            for &entry in entries.iter().take_while(|entry| entry.row != u32::MAX) {
                if entry.row as usize >= job.rows || !entry.score.is_finite() {
                    return Err(device_error("invalid Metal shortlist entry"));
                }
                shortlist.push(entry);
            }
            timings.readback = readback.elapsed();
            Ok(shortlist)
        }
    }
}
