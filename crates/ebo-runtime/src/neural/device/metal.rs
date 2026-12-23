//! Synchronous dispatch of bundled kernels. No input program
//! supplies shader text, buffer offsets or launch dimensions.
use super::{Job, Raw};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue,
    MTLCompileOptions, MTLComputeCommandEncoder, MTLComputePipelineState,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLResource, MTLResourceOptions, MTLSize,
};
use std::{cell::OnceCell, ptr::NonNull};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

type Result<T> = std::result::Result<T, String>;
type Object<T> = Retained<ProtocolObject<T>>;
type Buffer = Object<dyn MTLBuffer>;
type Pipeline = Object<dyn MTLComputePipelineState>;

struct Context {
    device: Object<dyn MTLDevice>,
    queue: Object<dyn MTLCommandQueue>,
    affine: Pipeline,
    affine_rows: [Pipeline; 2],
    mapped: [Pipeline; 2],
    counts: Pipeline,
    forward: Pipeline,
    reverse: Pipeline,
    parameters: Pipeline,
}

thread_local! {static GPU:OnceCell<Result<Context>>=const { OnceCell::new() };}

pub(super) fn run(job: &Job<'_>) -> Result<Raw> {
    autoreleasepool(|_| {
        GPU.with(|slot| match slot.get_or_init(Context::new) {
            Ok(gpu) => gpu.dispatch(job),
            Err(reason) => Err(reason.clone()),
        })
    })
}

impl Context {
    fn new() -> Result<Self> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let queue = device
            .newCommandQueue()
            .ok_or("cannot create Metal queue")?;
        let options = MTLCompileOptions::new();
        // Compatible with deployment targets predating MTLMathMode.
        #[allow(deprecated)]
        options.setFastMathEnabled(false);
        let source = NSString::from_str(include_str!("kernels.metal"));
        let library = device
            .newLibraryWithSource_options_error(&source, Some(&options))
            .map_err(|e| format!("Metal library: {e}"))?;
        let kernel = |name: &str| -> Result<Pipeline> {
            let f = library
                .newFunctionWithName(&NSString::from_str(name))
                .ok_or_else(|| format!("missing kernel {name}"))?;
            device
                .newComputePipelineStateWithFunction_error(&f)
                .map_err(|e| format!("{name}: {e}"))
        };
        Ok(Self {
            affine: kernel("ebo_affine4")?,
            affine_rows: [kernel("ebo_affine4_rows32")?, kernel("ebo_affine4_rows64")?],
            mapped: [kernel("ebo_mapped_f32")?, kernel("ebo_mapped_bf16")?],
            counts: kernel("ebo_counts")?,
            forward: kernel("ebo_forward")?,
            reverse: kernel("ebo_reverse")?,
            parameters: kernel("ebo_parameters")?,
            device,
            queue,
        })
    }
    fn output(&self, n: usize) -> Result<Buffer> {
        self.device
            .newBufferWithLength_options(n.max(1) * 4, MTLResourceOptions::StorageModeShared)
            .ok_or_else(|| "Metal allocation failed".into())
    }

    fn words(&self, values: &[u32]) -> Result<Buffer> {
        if values.is_empty() {
            return self.output(1);
        }
        // SAFETY: a nonempty initialized u32 slice stays alive through the
        // synchronous copy. The framework does not retain the host pointer.
        unsafe {
            self.device.newBufferWithBytes_length_options(
                NonNull::from(&values[0]).cast(),
                std::mem::size_of_val(values),
                MTLResourceOptions::StorageModeShared,
            )
        }
        .ok_or_else(|| "Metal upload failed".into())
    }
    fn floats(&self, values: &[f32]) -> Result<Buffer> {
        // SAFETY: f32 and u32 have the same size/alignment on supported
        // targets, every f32 bit pattern is valid u32, and both borrows
        // are immutable for the duration of the synchronous upload.
        let words =
            unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u32>(), values.len()) };
        self.words(words)
    }

    fn dispatch(&self, job: &Job<'_>) -> Result<Raw> {
        job.validate()?;
        let [rows, cols, _, _] = job.shape;
        let (m, n) = (rows as usize, cols as usize);
        let cb = self.queue.commandBuffer().ok_or("missing command buffer")?;
        let mut passes = vec![];
        let mut encode = |name: &'static str,
                          pipe: &Pipeline,
                          threads: usize,
                          buffers: &[&Buffer]|
         -> Result<()> {
            let encoder = cb
                .computeCommandEncoder()
                .ok_or("missing compute encoder")?;
            encoder.setComputePipelineState(pipe);
            for (index, buffer) in buffers.iter().enumerate() {
                // SAFETY: all entry points below are static, with indices
                // 0..7, offset zero and matching validated 32-bit buffers.
                // The default command buffer retains resources until done.
                // Serial encoders use default tracked read/write hazards.
                unsafe {
                    encoder.setBuffer_offset_atIndex(Some(buffer), 0, index);
                }
            }
            let width = pipe
                .threadExecutionWidth()
                .min(pipe.maxTotalThreadsPerThreadgroup())
                .max(1);
            let size = |width| MTLSize {
                width,
                height: 1,
                depth: 1,
            };
            encoder.dispatchThreadgroups_threadsPerThreadgroup(
                size(threads.div_ceil(width)),
                size(width),
            );
            encoder.endEncoding();
            passes.push(name);
            Ok(())
        };
        let shape = self.words(&job.shape)?;
        let x = if let Some(sparse) = job.sparse {
            let output = self.output(m * n)?;
            let r = self.words(&sparse.rows)?;
            let a = self.words(&sparse.left)?;
            let c = self.words(&sparse.cols)?;
            let b = self.words(&sparse.right)?;
            encode(
                "counts",
                &self.counts,
                m * n,
                &[&shape, &r, &a, &c, &b, &output],
            )?;
            output
        } else {
            self.floats(&job.x)?
        };
        let params = self.floats(&job.params)?;
        let draw = self.floats(&job.gates)?;
        let enabled = self.words(&job.enabled)?;
        let y = self.output(m)?;
        let jac = self.output(m)?;
        encode(
            "forward",
            &self.forward,
            m,
            &[&shape, &x, &params, &draw, &enabled, &y, &jac],
        )?;
        let mut gradients = None;
        let mut learning = None;
        if let Some(v) = &job.incoming {
            let dy = self.floats(v)?;
            let dz = self.output(m)?;
            let dx = self.output(m * n)?;
            encode(
                "reverse",
                &self.reverse,
                m,
                &[&shape, &dy, &y, &jac, &params, &enabled, &dz, &dx],
            )?;
            let rate = self.floats(&[job.rate.unwrap_or(0.0)])?;
            let dw = self.output(n + 1)?;
            let updated = self.output(n + 1)?;
            encode(
                "parameters",
                &self.parameters,
                n + 1,
                &[&shape, &x, &dz, &enabled, &params, &rate, &dw, &updated],
            )?;
            if job.rate.is_some() {
                let next = self.output(m)?;
                encode(
                    "rescore",
                    &self.forward,
                    m,
                    &[&shape, &x, &updated, &draw, &enabled, &next, &jac],
                )?;
                learning = Some((updated, next));
            }
            gradients = Some((dx, dw));
        }
        cb.commit();
        cb.waitUntilCompleted();
        if cb.status() != MTLCommandBufferStatus::Completed {
            return Err(format!("Metal command failed: {:?}", cb.error()));
        }
        let read = |buffer: &Buffer| -> Vec<f64> {
            // SAFETY: the command completed, the retained shared buffer
            // is no longer in device use, and every read output was written
            // by exactly one guarded lane per aligned 32-bit element.
            let len = buffer.length() / 4;
            let data = unsafe {
                std::slice::from_raw_parts(buffer.contents().cast::<f32>().as_ptr(), len)
            };
            data.iter().map(|&v| f64::from(v)).collect()
        };
        let (dx, dw) = gradients
            .as_ref()
            .map(|(a, b)| (read(a), read(b)))
            .unwrap_or_default();
        let (updated, rescored) = learning
            .as_ref()
            .map(|(a, b)| (read(a), read(b)))
            .unwrap_or_default();
        Ok(Raw {
            device: self.device.name().to_string(),
            passes,
            counts: job.sparse.map(|_| read(&x)),
            scores: read(&y),
            dx,
            dw,
            updated,
            rescored,
        })
    }
}

/// Return the live allocation of this synchronous dispatch's temporary
/// Metal buffers. This includes alignment, not pipeline or driver state.
#[derive(Default)]
pub struct Resident {
    inputs: [Option<(Buffer, Vec<u32>)>; 2],
    pub writes: usize,
}
impl Resident {
    fn update(&mut self, gpu: &Context, j: usize, x: &[f32]) -> Result<Buffer> {
        let slot = &mut self.inputs[j];
        if let Some((buffer, words)) = slot
            && words.len() == x.len()
        {
            for (i, (prior, v)) in words.iter_mut().zip(x).enumerate() {
                if *prior != v.to_bits() {
                    // SAFETY: the buffer is shared memory allocated for exactly this many words.
                    // Previous submissions complete synchronously. Only this owner can write.
                    unsafe {
                        buffer
                            .contents()
                            .cast::<u32>()
                            .as_ptr()
                            .add(i)
                            .write(v.to_bits())
                    };
                    *prior = v.to_bits();
                    self.writes += 1;
                }
            }
            return Ok(buffer.clone());
        }
        let buf = gpu.floats(x)?;
        *slot = Some((buf.clone(), x.iter().map(|v| v.to_bits()).collect()));
        self.writes += x.len();
        Ok(buf)
    }
}
pub(crate) fn dense(
    x: &[f32],
    w: &[f32],
    y: &mut [f32],
    k: usize,
    transposed: bool,
) -> Result<usize> {
    dense_impl(x, w, y, k, transposed, None)
}
/// Blocks of eight input rows in one threadgroup.
const GROUP: usize = 4;
pub(crate) fn dense_impl(
    x: &[f32],
    w: &[f32],
    y: &mut [f32],
    k: usize,
    transposed: bool,
    mut resident: Option<&mut Resident>,
) -> Result<usize> {
    if k == 0
        || x.is_empty()
        || w.is_empty()
        || !x.len().is_multiple_of(k)
        || !w.len().is_multiple_of(k)
        || [x.len(), w.len(), y.len()]
            .iter()
            .any(|&n| n > u32::MAX as usize)
    {
        return Err("invalid Metal dimensions".into());
    }
    let (m, n) = (x.len() / k, w.len() / k);
    if m.checked_mul(n) != Some(y.len()) {
        return Err("invalid Metal output".into());
    }
    autoreleasepool(|_| {
        GPU.with(|slot| {
            let gpu = slot
                .get_or_init(Context::new)
                .as_ref()
                .map_err(Clone::clone)?;
            let upload = |a: &[f32]| {
                // SAFETY: f32 and u32 have identical alignment and width and all bits are valid.
                gpu.words(unsafe { std::slice::from_raw_parts(a.as_ptr().cast(), a.len()) })
            };

            #[cfg(feature = "decoder-profile")]
            let _upload = crate::decoder_profile::span(
                "upload",
                std::mem::size_of_val(x) + std::mem::size_of_val(w),
            );
            let buffers = [
                gpu.words(&[m as u32, k as u32, n as u32, transposed as u32])?,
                match &mut resident {
                    Some(r) => r.update(gpu, 0, x)?,
                    None => upload(x)?,
                },
                match &mut resident {
                    Some(r) => r.update(gpu, 1, w)?,
                    None => upload(w)?,
                },
                gpu.output(y.len())?,
            ];
            #[cfg(feature = "decoder-profile")]
            drop(_upload);
            #[cfg(feature = "decoder-profile")]
            let _submit = crate::decoder_profile::span("submit", 0);
            let cb = gpu.queue.commandBuffer().ok_or("missing command buffer")?;
            let encoder = cb.computeCommandEncoder().ok_or("missing encoder")?;
            let pipe = &gpu.mapped[0];
            encoder.setComputePipelineState(pipe);
            for (i, b) in buffers.iter().enumerate() {
                // SAFETY: validated element counts and fixed shader signature above.
                unsafe {
                    encoder.setBuffer_offset_atIndex(Some(b), 0, i);
                }
            }
            // Each lane multiplies eight input rows by one weight row. Lanes in
            // one group share their weight rows, which stay in the GPU cache.
            let width = pipe.threadExecutionWidth();
            let blocks = m.div_ceil(8);
            let height = blocks.min(GROUP);
            encoder.dispatchThreadgroups_threadsPerThreadgroup(
                MTLSize {
                    width: n.div_ceil(width),
                    height: blocks.div_ceil(height),
                    depth: 1,
                },
                MTLSize {
                    width,
                    height,
                    depth: 1,
                },
            );
            encoder.endEncoding();
            cb.commit();
            #[cfg(feature = "decoder-profile")]
            drop(_submit);
            #[cfg(feature = "decoder-profile")]
            let _wait = crate::decoder_profile::span("wait", 0);
            cb.waitUntilCompleted();
            if cb.status() != MTLCommandBufferStatus::Completed {
                return Err(format!("Metal failed: {:?}", cb.error()));
            }
            // SAFETY: completed shader writes every element exactly once.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    buffers[3].contents().cast::<f32>().as_ptr(),
                    y.as_mut_ptr(),
                    y.len(),
                )
            }
            Ok(buffers.iter().map(|b| b.allocatedSize()).sum())
        })
    })
}

/// Retain the packed model on the same Metal device as the evaluator.
/// Only activations, a five-word descriptor and results change between calls.
pub(crate) struct Packed4 {
    codes: std::rc::Rc<Mapped>,
    offset: usize,
    params: Buffer,
    group: usize,
    rows: usize,
    cols: usize,
}
impl Packed4 {
    pub(crate) fn upload(
        rows: usize,
        cols: usize,
        bytes: &[u8],
        params: &[[f32; 2]],
        home: Option<(std::rc::Rc<Mapped>, usize)>,
    ) -> Result<Self> {
        let n = rows
            .checked_mul(cols)
            .filter(|&v| v != 0 && v <= u32::MAX as usize)
            .ok_or("invalid Metal Q4 size")?;
        let group = n.checked_div(params.len()).ok_or("empty affine metadata")?;
        if !matches!(group, 32 | 64)
            || !cols.is_multiple_of(group)
            || bytes.len() != n / 2
            || params.len() != n / group
        {
            return Err("invalid Metal Q4 storage".into());
        }
        // Read the codes inside the checkpoint file when Metal can address
        // them there. A copy is aligned even where the file is not.
        let (codes, offset) = match home {
            Some((file, offset))
                if file.aligned(offset, 4)
                    && offset
                        .checked_add(bytes.len())
                        .is_some_and(|end| end <= file.len) =>
            {
                (file, offset)
            }
            _ => (std::rc::Rc::new(Mapped::copy(bytes)?), 0),
        };
        autoreleasepool(|_| {
            GPU.with(|slot| {
                let gpu = slot
                    .get_or_init(Context::new)
                    .as_ref()
                    .map_err(Clone::clone)?;
                Ok(Self {
                    codes,
                    offset,
                    params: gpu.floats(params.as_flattened())?,
                    group,
                    rows,
                    cols,
                })
            })
        })
    }

    pub(crate) fn project(&self, x: &[f32], y: &mut [f32], reverse: bool) -> Result<usize> {
        let (k, n) = if reverse {
            (self.rows, self.cols)
        } else {
            (self.cols, self.rows)
        };
        let m = x.len() / k;
        if m == 0
            || x.len() != m * k
            || m.checked_mul(n) != Some(y.len())
            || x.len() > u32::MAX as usize
            || y.len() > u32::MAX as usize
        {
            return Err("invalid Metal Q4 projection dimensions".into());
        }
        autoreleasepool(|_| {
            GPU.with(|slot| {
                let gpu = slot
                    .get_or_init(Context::new)
                    .as_ref()
                    .map_err(Clone::clone)?;
                let shape = gpu.words(&[
                    m as u32,
                    k as u32,
                    n as u32,
                    reverse as u32,
                    self.group as u32,
                ])?;
                let input = gpu.floats(x)?;
                let output = gpu.output(y.len())?;
                let cb = gpu
                    .queue
                    .commandBuffer()
                    .ok_or("missing Metal Q4 command buffer")?;
                let enc = cb
                    .computeCommandEncoder()
                    .ok_or("missing Metal Q4 encoder")?;
                let pipe = if reverse {
                    &gpu.affine
                } else {
                    &gpu.affine_rows[usize::from(self.group == 64)]
                };
                enc.setComputePipelineState(pipe);
                for (index, (b, offset)) in [
                    (&shape, 0),
                    (&input, 0),
                    (&self.codes.buffer, self.codes.start + self.offset),
                    (&self.params, 0),
                    (&output, 0),
                ]
                .into_iter()
                .enumerate()
                {
                    // SAFETY: every packed kernel has these five fixed indices. Matrix
                    // lengths and u32 addressability were checked before encoding.
                    unsafe { enc.setBuffer_offset_atIndex(Some(b), offset, index) };
                }
                let w = pipe.threadExecutionWidth();
                let size = |width| MTLSize {
                    width,
                    height: 1,
                    depth: 1,
                };
                // The forward kernel covers four input rows per lane.
                let groups = if reverse {
                    size(y.len().div_ceil(w))
                } else {
                    MTLSize {
                        width: n.div_ceil(w),
                        height: m.div_ceil(4),
                        depth: 1,
                    }
                };
                enc.dispatchThreadgroups_threadsPerThreadgroup(groups, size(w));
                enc.endEncoding();
                cb.commit();
                cb.waitUntilCompleted();
                if cb.status() != MTLCommandBufferStatus::Completed {
                    return Err(format!("Metal Q4 projection failed: {:?}", cb.error()));
                }
                // SAFETY: every in-range float is written once and all writes
                // completed before reading this disjoint shared output buffer.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        output.contents().cast::<f32>().as_ptr(),
                        y.as_mut_ptr(),
                        y.len(),
                    )
                }
                // The codes and group pairs belong to the resident handle.
                Ok(shape.allocatedSize() + input.allocatedSize() + output.allocatedSize())
            })
        })
    }
}

unsafe extern "C" {
    safe fn getpagesize() -> i32;
}

/// Checkpoint bytes the GPU can address for as long as this handle lives.
/// `open` shares a file's private mapping and copies nothing. `copy` uploads
/// one matrix whose position in the file Metal cannot address.
pub(crate) struct Mapped {
    // Declared before the mapping so that the buffer is released first.
    buffer: Buffer,
    _file: Option<ebo_binary::Bytes>,
    len: usize,
    /// Where the file begins. Matrix offsets count from here.
    start: usize,
}
/// Position and layout of one matrix inside a mapped file. `transposed`
/// means [out,in] storage, matching `x @ transpose(w, 0, 1)`.
pub(crate) struct Matrix {
    pub(crate) offset: usize,
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) half: bool,
    pub(crate) transposed: bool,
}
impl Mapped {
    /// None when the storage cannot be shared: it is not a page-aligned
    /// mapping or it is larger than one Metal buffer may be.
    pub(crate) fn open(file: &ebo_binary::Bytes) -> Result<Option<Self>> {
        let Some((bytes, start)) = file.pages() else {
            return Ok(None);
        };
        let page = getpagesize() as usize;
        if bytes.is_empty() || !(bytes.as_ptr() as usize).is_multiple_of(page) {
            return Ok(None);
        }
        autoreleasepool(|_| {
            GPU.with(|slot| {
                let gpu = slot
                    .get_or_init(Context::new)
                    .as_ref()
                    .map_err(Clone::clone)?;
                let length = bytes.len().next_multiple_of(page);
                if length > gpu.device.maxBufferLength() {
                    return Ok(None);
                }
                // SAFETY: the pointer starts a live mapping whose final page
                // is mapped in full. `_file` keeps it alive for longer than the
                // buffer. The mapping is read-only and every kernel that
                // receives this buffer declares it const.
                let buffer = unsafe {
                    gpu.device
                        .newBufferWithBytesNoCopy_length_options_deallocator(
                            NonNull::from(&bytes[0]).cast(),
                            length,
                            MTLResourceOptions::StorageModeShared,
                            None,
                        )
                };
                Ok(buffer.map(|buffer| Self {
                    buffer,
                    _file: Some(file.clone()),
                    len: bytes.len() - start,
                    start,
                }))
            })
        })
    }

    pub(crate) fn copy(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() {
            return Err("empty Metal weight".into());
        }
        autoreleasepool(|_| {
            GPU.with(|slot| {
                let gpu = slot
                    .get_or_init(Context::new)
                    .as_ref()
                    .map_err(Clone::clone)?;
                // SAFETY: nonempty initialized bytes, copied synchronously
                // into an aligned device allocation.
                let buffer = unsafe {
                    gpu.device.newBufferWithBytes_length_options(
                        NonNull::from(&bytes[0]).cast(),
                        bytes.len(),
                        MTLResourceOptions::StorageModeShared,
                    )
                }
                .ok_or("Metal weight upload failed")?;
                Ok(Self {
                    buffer,
                    _file: None,
                    len: bytes.len(),
                    start: 0,
                })
            })
        })
    }

    /// Whether an element of `width` bytes at this file position is aligned.
    pub(crate) fn aligned(&self, offset: usize, width: usize) -> bool {
        (self.start + offset).is_multiple_of(width)
    }

    pub(crate) fn project(&self, w: &Matrix, x: &[f32], y: &mut [f32]) -> Result<()> {
        let (k, n) = if w.transposed {
            (w.cols, w.rows)
        } else {
            (w.rows, w.cols)
        };
        let width = if w.half { 2 } else { 4 };
        let end = k
            .checked_mul(n)
            .and_then(|v| v.checked_mul(width))
            .and_then(|v| v.checked_add(w.offset));
        if k == 0
            || x.is_empty()
            || !x.len().is_multiple_of(k)
            || (x.len() / k).checked_mul(n) != Some(y.len())
            || !self.aligned(w.offset, width)
            || end.is_none_or(|v| v > self.len)
            || [x.len(), y.len()].iter().any(|&v| v > u32::MAX as usize)
        {
            return Err("invalid mapped Metal projection".into());
        }
        let m = x.len() / k;
        autoreleasepool(|_| {
            GPU.with(|slot| {
                let gpu = slot
                    .get_or_init(Context::new)
                    .as_ref()
                    .map_err(Clone::clone)?;
                #[cfg(feature = "decoder-profile")]
                let _upload = crate::decoder_profile::span("upload", std::mem::size_of_val(x));
                let shape = gpu.words(&[m as u32, k as u32, n as u32, w.transposed as u32])?;
                let input = gpu.floats(x)?;
                let output = gpu.output(y.len())?;
                #[cfg(feature = "decoder-profile")]
                drop(_upload);
                #[cfg(feature = "decoder-profile")]
                let _submit = crate::decoder_profile::span("submit", 0);
                let cb = gpu.queue.commandBuffer().ok_or("missing command buffer")?;
                let encoder = cb.computeCommandEncoder().ok_or("missing encoder")?;
                let pipe = &gpu.mapped[usize::from(w.half)];
                encoder.setComputePipelineState(pipe);
                for (i, (b, offset)) in [
                    (&shape, 0),
                    (&input, 0),
                    (&self.buffer, self.start + w.offset),
                    (&output, 0),
                ]
                .into_iter()
                .enumerate()
                {
                    // SAFETY: both entry points declare these four buffers.
                    // The matrix range, its element alignment and the input
                    // and output lengths were checked above.
                    unsafe { encoder.setBuffer_offset_atIndex(Some(b), offset, i) };
                }
                let width = pipe.threadExecutionWidth();
                encoder.dispatchThreadgroups_threadsPerThreadgroup(
                    MTLSize {
                        width: n.div_ceil(width),
                        height: m.div_ceil(8),
                        depth: 1,
                    },
                    MTLSize {
                        width,
                        height: 1,
                        depth: 1,
                    },
                );
                encoder.endEncoding();
                cb.commit();
                #[cfg(feature = "decoder-profile")]
                drop(_submit);
                #[cfg(feature = "decoder-profile")]
                let _wait = crate::decoder_profile::span("wait", 0);
                cb.waitUntilCompleted();
                if cb.status() != MTLCommandBufferStatus::Completed {
                    return Err(format!("Metal projection failed: {:?}", cb.error()));
                }
                // SAFETY: the completed kernel wrote every element once.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        output.contents().cast::<f32>().as_ptr(),
                        y.as_mut_ptr(),
                        y.len(),
                    )
                }
                Ok(())
            })
        })
    }
}
