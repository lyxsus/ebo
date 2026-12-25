//! Run a compiled function over many rows in one Metal kernel launch. The
//! answers of a launch also describe those of WebGPU.
use super::{Function, Input, Type};

/// The answers of one launch. `None` marks a row for the virtual machine.
pub struct Answers {
    pub values: Vec<Option<Input>>,
    pub device: String,
}

#[cfg(all(feature = "metal", target_os = "macos"))]
pub use metal::Kernel;

/// Metal exists on macOS only.
#[cfg(not(all(feature = "metal", target_os = "macos")))]
pub struct Kernel;
#[cfg(not(all(feature = "metal", target_os = "macos")))]
impl Kernel {
    pub fn new(f: &Function) -> Result<Self, String> {
        #[cfg(feature = "metal")]
        f.metal()?;
        #[cfg(not(feature = "metal"))]
        let _ = f;
        Err(crate::neural::device::metal_unavailable("Metal needs macOS").into())
    }
    pub fn run(&self, _: &[Vec<Input>]) -> Result<Answers, String> {
        Err(crate::neural::device::metal_unavailable("Metal needs macOS").into())
    }
}

/// One row is one word per parameter.
pub(super) fn word(input: Input) -> u64 {
    match input {
        Input::Float32(x) => x.to_bits().into(),
        Input::Float64(x) => x.to_bits(),
        Input::Int(n) => n as u64,
        Input::Bool(b) => b.into(),
    }
}

/// The input buffer of a WebGPU shader: two words for each argument, the low
/// one first.
pub fn shader_input(rows: &[Vec<Input>]) -> Vec<u32> {
    rows.iter()
        .flatten()
        .flat_map(|x| {
            let word = word(*x);
            [word as u32, (word >> 32) as u32]
        })
        .collect()
}

/// The answers in the output buffer of a WebGPU shader: the result's two words
/// and a flag for each row.
pub fn shader_answers(result: Type, output: &[u32]) -> Vec<Option<Input>> {
    output
        .chunks_exact(super::wgsl::ANSWER)
        .map(|row| {
            let word = u64::from(row[0]) | u64::from(row[1]) << 32;
            (row[2] == 0).then(|| answer(result, word))
        })
        .collect()
}

/// The value of a kernel's answer word.
pub(super) fn answer(ty: Type, word: u64) -> Input {
    match ty {
        Type::Float32 => Input::Float32(f32::from_bits(word as u32)),
        Type::Float64 => Input::Float64(f64::from_bits(word)),
        Type::Int => Input::Int(word as i64),
        Type::Bool => Input::Bool(word != 0),
    }
}

#[cfg(all(feature = "metal", target_os = "macos"))]
mod metal {
    use super::{Answers, Function, Input, Type, answer, word};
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
    use std::ptr::NonNull;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {}

    type Object<T> = Retained<ProtocolObject<T>>;

    /// Rows in one launch. Larger inputs would hold too much shared memory.
    const ROWS: usize = 1 << 22;

    pub struct Kernel {
        device: Object<dyn MTLDevice>,
        queue: Object<dyn MTLCommandQueue>,
        pipeline: Object<dyn MTLComputePipelineState>,
        parameters: Vec<Type>,
        result: Type,
    }

    impl Kernel {
        pub fn new(f: &Function) -> Result<Self, String> {
            let source = f.metal()?;
            if f.parameters.is_empty() {
                return Err("a function without inputs has no rows".into());
            }
            autoreleasepool(|_| {
                let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
                let queue = device
                    .newCommandQueue()
                    .ok_or("cannot create a Metal queue")?;
                let options = MTLCompileOptions::new();
                // Compatible with deployment targets predating MTLMathMode.
                #[allow(deprecated)]
                options.setFastMathEnabled(false);
                let library = device
                    .newLibraryWithSource_options_error(
                        &NSString::from_str(&source),
                        Some(&options),
                    )
                    .map_err(|e| format!("Metal library: {e}"))?;
                let entry = library
                    .newFunctionWithName(&NSString::from_str("ebo_rows"))
                    .ok_or("missing kernel")?;
                let pipeline = device
                    .newComputePipelineStateWithFunction_error(&entry)
                    .map_err(|e| format!("Metal pipeline: {e}"))?;
                Ok(Self {
                    device,
                    queue,
                    pipeline,
                    parameters: f.parameters.iter().map(|(_, t)| *t).collect(),
                    result: f.result,
                })
            })
        }

        /// Compute all rows with a single dispatch.
        pub fn run(&self, rows: &[Vec<Input>]) -> Result<Answers, String> {
            if rows.len() > ROWS {
                return Err(format!("one launch takes at most {ROWS} rows"));
            }
            let device = self.device.name().to_string();
            if rows.is_empty() {
                return Ok(Answers {
                    values: vec![],
                    device,
                });
            }
            let mut words = Vec::with_capacity(rows.len() * self.parameters.len());
            for row in rows {
                if row.len() != self.parameters.len()
                    || row.iter().zip(&self.parameters).any(|(x, t)| x.ty() != *t)
                {
                    return Err("arguments do not match the compiled types".into());
                }
                words.extend(row.iter().map(|x| word(*x)));
            }
            autoreleasepool(|_| {
                let shared = MTLResourceOptions::StorageModeShared;
                // SAFETY: `words` is a nonempty initialized slice that lives
                // through the call, which copies it.
                let input = unsafe {
                    self.device.newBufferWithBytes_length_options(
                        NonNull::from(&words[0]).cast(),
                        words.len() * 8,
                        shared,
                    )
                }
                .ok_or("Metal upload failed")?;
                let output = self
                    .device
                    .newBufferWithLength_options(rows.len() * 8, shared)
                    .ok_or("Metal allocation failed")?;
                let flags = self
                    .device
                    .newBufferWithLength_options(rows.len(), shared)
                    .ok_or("Metal allocation failed")?;
                let commands = self.queue.commandBuffer().ok_or("missing command buffer")?;
                let encoder = commands
                    .computeCommandEncoder()
                    .ok_or("missing compute encoder")?;
                encoder.setComputePipelineState(&self.pipeline);
                // SAFETY: the three indices match the kernel's buffers, each
                // sized for one entry per row, and the command buffer keeps
                // them alive until it completes.
                unsafe {
                    encoder.setBuffer_offset_atIndex(Some(&input), 0, 0);
                    encoder.setBuffer_offset_atIndex(Some(&output), 0, 1);
                    encoder.setBuffer_offset_atIndex(Some(&flags), 0, 2);
                }
                let size = |width| MTLSize {
                    width,
                    height: 1,
                    depth: 1,
                };
                let group = self
                    .pipeline
                    .threadExecutionWidth()
                    .min(self.pipeline.maxTotalThreadsPerThreadgroup())
                    .max(1);
                encoder.dispatchThreads_threadsPerThreadgroup(size(rows.len()), size(group));
                encoder.endEncoding();
                commands.commit();
                commands.waitUntilCompleted();
                if commands.status() != MTLCommandBufferStatus::Completed {
                    return Err(format!("Metal command failed: {:?}", commands.error()));
                }
                // SAFETY: the command completed, both buffers are shared
                // memory of these sizes and every element was written.
                let (output, flags) = unsafe {
                    (
                        std::slice::from_raw_parts(
                            output.contents().cast::<u64>().as_ptr(),
                            rows.len(),
                        ),
                        std::slice::from_raw_parts(
                            flags.contents().cast::<u8>().as_ptr(),
                            rows.len(),
                        ),
                    )
                };
                let values = output
                    .iter()
                    .zip(flags)
                    .map(|(&word, &flag)| (flag == 0).then(|| answer(self.result, word)))
                    .collect();
                Ok(Answers { values, device })
            })
        }
    }
}
