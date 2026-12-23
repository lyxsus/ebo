//! Run a compiled function over many rows with WebGPU, which reaches the GPUs
//! of macOS, Linux and Windows. A browser runs the same shader itself.
use super::{Function, Input, Type, gpu::Answers, wgsl};
use wgpu::util::DeviceExt;

/// Rows in one launch. Larger inputs run as several, so that no launch holds
/// much memory or runs long enough for the system to stop it.
const ROWS: usize = 1 << 20;

pub struct Kernel {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    parameters: Vec<Type>,
    result: Type,
    name: String,
    /// Rows that one launch takes on this device.
    rows: usize,
}

impl Kernel {
    pub fn new(f: &Function) -> Result<Self, String> {
        let source = f.wgsl()?;
        if f.parameters.is_empty() {
            return Err("a function without inputs has no rows".into());
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("no WebGPU device: {e}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| format!("no WebGPU device: {e}"))?;
        let info = adapter.get_info();
        let limits = device.limits();
        let bytes = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        let row = (8 * f.parameters.len()).max(4 * wgsl::ANSWER);
        let rows = usize::try_from(bytes / row as u64)
            .unwrap_or(ROWS)
            .min(limits.max_compute_workgroups_per_dimension as usize * wgsl::WORKGROUP)
            .min(ROWS);
        if rows == 0 {
            return Err("a row is too large for this device".into());
        }
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("ebo_rows"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(format!("WebGPU pipeline: {e}"));
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            parameters: f.parameters.iter().map(|(_, t)| *t).collect(),
            result: f.result,
            name: format!("{} ({})", info.name, info.backend),
            rows,
        })
    }

    /// The launches that this many rows take.
    pub fn launches(&self, rows: usize) -> usize {
        rows.div_ceil(self.rows)
    }

    pub fn run(&self, rows: &[Vec<Input>]) -> Result<Answers, String> {
        if rows.iter().any(|row| {
            row.len() != self.parameters.len()
                || row.iter().zip(&self.parameters).any(|(x, t)| x.ty() != *t)
        }) {
            return Err("arguments do not match the compiled types".into());
        }
        let mut values = Vec::with_capacity(rows.len());
        for chunk in rows.chunks(self.rows) {
            self.launch(chunk, &mut values)?;
        }
        Ok(Answers {
            values,
            device: self.name.clone(),
        })
    }

    fn launch(&self, rows: &[Vec<Input>], values: &mut Vec<Option<Input>>) -> Result<(), String> {
        let device = &self.device;
        let words = rows
            .iter()
            .flatten()
            .flat_map(|x| {
                let word = super::gpu::word(*x);
                [word as u32, (word >> 32) as u32]
            })
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let size = (rows.len() * wgsl::ANSWER * 4) as u64;
        let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &words,
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        let mut commands = device.create_command_encoder(&Default::default());
        {
            let mut pass = commands.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(rows.len().div_ceil(wgsl::WORKGROUP) as u32, 1, 1);
        }
        commands.copy_buffer_to_buffer(&output, 0, &read, 0, size);
        self.queue.submit([commands.finish()]);
        // Scopes close in the reverse order of opening.
        for scope in [memory, invalid] {
            if let Some(e) = pollster::block_on(scope.pop()) {
                return Err(format!("WebGPU command failed: {e}"));
            }
        }
        let (send, receive) = std::sync::mpsc::channel();
        read.slice(..).map_async(wgpu::MapMode::Read, move |done| {
            let _ = send.send(done);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("WebGPU command failed: {e}"))?;
        receive
            .recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("WebGPU readback failed: {e}"))?;
        let bytes = read
            .slice(..)
            .get_mapped_range()
            .map_err(|e| format!("WebGPU readback failed: {e}"))?;
        values.extend(bytes.chunks_exact(wgsl::ANSWER * 4).map(|row| {
            let word = |i: usize| u32::from_le_bytes(row[4 * i..4 * i + 4].try_into().unwrap());
            (word(2) == 0).then(|| {
                super::gpu::answer(self.result, u64::from(word(0)) | u64::from(word(1)) << 32)
            })
        }));
        Ok(())
    }
}
