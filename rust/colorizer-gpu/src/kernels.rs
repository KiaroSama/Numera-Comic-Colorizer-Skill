use crate::{MemoryBudget, compute_tile_plan};
use colorcore_rs::{ComputeKernel, CoreError, CoreResult};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub const COMPOSE_TILE_BYTES_PER_PIXEL: u64 = 4 * size_of::<[f32; 4]>() as u64;

pub struct GpuComputeKernel {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    budget: MemoryBudget,
    retry: bool,
    lost: Arc<AtomicBool>,
    dispatch: Mutex<Option<Readback>>,
}
struct Readback {
    result: wgpu::Buffer,
    staging: wgpu::Buffer,
}
impl Readback {
    fn new(device: &wgpu::Device, size: u64) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            result: buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC),
            staging: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
        }
    }
}
impl GpuComputeKernel {
    /// End the preceding render's buffer reservation before beginning a new render.
    pub fn set_memory_budget(&mut self, budget: MemoryBudget) -> CoreResult<()> {
        let readback = self
            .dispatch
            .get_mut()
            .map_err(|_| CoreError::Backend("GPU dispatch lock poisoned".into()))?;
        *readback = None;
        self.budget = budget;
        Ok(())
    }

    pub(crate) fn new(
        adapter: &wgpu::Adapter,
        budget: MemoryBudget,
        retry: bool,
    ) -> CoreResult<Self> {
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(backend)?;
        let lost = Arc::new(AtomicBool::new(false));
        let status = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            status.store(true, Ordering::Release);
            tracing::warn!(?reason, %message, "GPU device lost");
        });
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Color composition"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/compose.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(backend(error));
        }
        Ok(Self {
            device,
            queue,
            pipeline,
            budget,
            retry,
            lost,
            dispatch: Mutex::new(None),
        })
    }
    fn tile(
        &self,
        readback: &Readback,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        let device = &self.device;
        let input = |bytes: &[u8]| -> CoreResult<wgpu::Buffer> {
            // wgpu's create_buffer_init panics if its mapped-range acquisition fails.
            let buffer = scoped(device, || {
                Ok(device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes.len() as u64,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: true,
                }))
            })?;
            let mut view = buffer.get_mapped_range_mut(..).map_err(backend)?;
            view.copy_from_slice(bytes);
            drop(view);
            buffer.unmap();
            Ok(buffer)
        };
        let size = std::mem::size_of_val(source) as u64;
        let source = input(bytemuck::cast_slice(source))?;
        let field = input(bytemuck::cast_slice(field))?;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[(0, &source), (1, &field), (2, &readback.result)].map(
                |(binding, buffer)| wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                },
            ),
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((output.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&readback.result, 0, &readback.staging, 0, size);
        let submission = checked_submission(self.queue.submit([encoder.finish()]), &self.lost)?;
        let (send, receive) = std::sync::mpsc::channel();
        let slice = readback.staging.slice(..size);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = send.send(result);
        });
        let poll = device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(30)),
        });
        ensure_device(&self.lost)?;
        poll.map_err(backend)?;
        let mapped = receive.recv_timeout(Duration::from_secs(2));
        ensure_device(&self.lost)?;
        mapped.map_err(backend)?.map_err(backend)?;
        let view = slice.get_mapped_range().map_err(backend)?;
        bytemuck::cast_slice_mut(output).copy_from_slice(&view);
        drop(view);
        readback.staging.unmap();
        Ok(())
    }
}
impl ComputeKernel for GpuComputeKernel {
    fn backend_name(&self) -> &str {
        "gpu"
    }
    fn permits_cpu_retry(&self) -> bool {
        self.retry
    }
    fn compose_linear_buffer(
        &self,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        if source.len() != field.len() || source.len() != output.len() {
            return Err(CoreError::Invalid("compute buffer length"));
        }
        if source.is_empty() {
            return Ok(());
        }
        let mut readback = self
            .dispatch
            .lock()
            .map_err(|_| CoreError::Backend("GPU dispatch lock poisoned".into()))?;
        ensure_device(&self.lost)?;
        let limits = self.device.limits();
        let budget = MemoryBudget {
            bytes: self
                .budget
                .bytes
                .min(limits.max_storage_buffer_binding_size.saturating_mul(4))
                .min(limits.max_buffer_size.saturating_mul(4))
                .min(u64::from(limits.max_compute_workgroups_per_dimension) * 64 * 64),
        };
        let width = u32::try_from(source.len()).map_err(backend)?;
        let tile =
            compute_tile_plan(width, 1, COMPOSE_TILE_BYTES_PER_PIXEL, budget)?.width as usize;
        let tile_bytes = (tile * size_of::<[f32; 4]>()) as u64;
        if readback
            .as_ref()
            .is_some_and(|v| v.result.size() < tile_bytes)
        {
            *readback = None;
        }
        let result = (|| {
            if readback.is_none() {
                *readback = Some(scoped(&self.device, || {
                    Ok(Readback::new(&self.device, tile_bytes))
                })?);
            }
            let buffers = readback
                .as_ref()
                .ok_or_else(|| backend("GPU readback allocation failed"))?;
            source
                .chunks(tile)
                .zip(field.chunks(tile))
                .zip(output.chunks_mut(tile))
                .try_for_each(|((s, f), o)| scoped(&self.device, || self.tile(buffers, s, f, o)))
        })();
        finish_dispatch(result, &self.lost, &mut readback, output)
    }
}

fn finish_dispatch(
    result: CoreResult<()>,
    lost: &AtomicBool,
    readback: &mut Option<Readback>,
    output: &mut [[f32; 4]],
) -> CoreResult<()> {
    let result = ensure_device(lost).and(result);
    if result.is_err() {
        *readback = None;
        output.fill([0.0; 4]);
    }
    result
}

fn scoped<T>(device: &wgpu::Device, operation: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = operation();
    let error = [
        pollster::block_on(validation.pop()),
        pollster::block_on(internal.pop()),
        pollster::block_on(memory.pop()),
    ]
    .into_iter()
    .flatten()
    .next();
    match (result, error) {
        (Ok(_), Some(error)) => Err(backend(error)),
        (result, _) => result,
    }
}

fn ensure_device(lost: &AtomicBool) -> CoreResult<()> {
    if lost.load(Ordering::Acquire) {
        return Err(CoreError::DeviceLost("wgpu reported device loss".into()));
    }
    Ok(())
}

fn checked_submission<T>(submission: Option<T>, lost: &AtomicBool) -> CoreResult<T> {
    // The loss callback can fire inside submit. Preserve the signal for automatic CPU retry.
    ensure_device(lost)?;
    submission.ok_or_else(|| backend("Native GPU queue did not start the tile submission"))
}

fn backend(error: impl std::fmt::Display) -> CoreError {
    CoreError::Backend(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_distinguishes_a_lost_device_from_a_backend_refusal() {
        let lost = AtomicBool::new(false);
        assert_eq!(checked_submission(Some(42), &lost).unwrap(), 42);
        assert!(matches!(
            checked_submission(None::<u32>, &lost),
            Err(CoreError::Backend(_))
        ));
        lost.store(true, Ordering::Release);
        assert!(matches!(
            checked_submission(None::<u32>, &lost),
            Err(CoreError::DeviceLost(_))
        ));
    }

    #[test]
    fn dispatch_completion_preserves_device_loss_and_distinguishes_other_errors() {
        let mut readback = None;
        let mut output = [[1.0; 4]];
        let lost = AtomicBool::new(false);
        assert!(finish_dispatch(Ok(()), &lost, &mut readback, &mut output).is_ok());
        assert_eq!(output, [[1.0; 4]]);
        let result = finish_dispatch(
            Err(CoreError::Backend("map failed".into())),
            &lost,
            &mut readback,
            &mut output,
        );
        assert!(matches!(result, Err(CoreError::Backend(_))));
        assert_eq!(output, [[0.0; 4]]);

        output.fill([1.0; 4]);
        lost.store(true, Ordering::Release);
        let result = finish_dispatch(
            Err(CoreError::Backend("map failed".into())),
            &lost,
            &mut readback,
            &mut output,
        );
        assert!(matches!(result, Err(CoreError::DeviceLost(_))));
        assert_eq!(output, [[0.0; 4]]);
        output.fill([1.0; 4]);
        assert!(matches!(
            finish_dispatch(Ok(()), &lost, &mut readback, &mut output),
            Err(CoreError::DeviceLost(_))
        ));
        assert_eq!(output, [[0.0; 4]]);
    }

    #[test]
    fn native_queue_reads_back_each_submitted_tile() {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN | wgpu::Backends::DX12;
        let backends = descriptor.backends;
        let instance = wgpu::Instance::new(descriptor);
        let Some(adapter) = pollster::block_on(instance.enumerate_adapters(backends))
            .into_iter()
            .next()
        else {
            return;
        };
        // A software adapter can exercise native queue semantics on headless CI.
        let mut kernel =
            GpuComputeKernel::new(&adapter, MemoryBudget { bytes: 128 }, false).unwrap();
        let source = [[1.0, 0.5, 0.25, 1.0], [0.5; 4], [0.25; 4]];
        let field = [[0.5, 0.25, 1.0, 1.0], [1.0; 4], [0.0; 4]];
        let mut output = [[-1.0; 4]; 3];
        kernel
            .compose_linear_buffer(&source[..1], &field[..1], &mut output[..1])
            .unwrap();
        assert_eq!(output[0], [0.5, 0.125, 0.25, 1.0]);
        assert_eq!(
            kernel
                .dispatch
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .staging
                .size(),
            16
        );
        kernel
            .compose_linear_buffer(&source, &field, &mut output)
            .unwrap();
        assert_eq!(output, [[0.5, 0.125, 0.25, 1.0], [0.5; 4], [0.25; 4]]);
        kernel
            .compose_linear_buffer(&source[2..], &field[..1], &mut output[..1])
            .unwrap();
        assert_eq!(output[0], [0.125, 0.0625, 0.25, 0.25]);
        let readback = kernel.dispatch.lock().unwrap();
        assert_eq!(readback.as_ref().unwrap().staging.size(), 32);
        drop(readback);
        kernel
            .set_memory_budget(MemoryBudget {
                bytes: COMPOSE_TILE_BYTES_PER_PIXEL,
            })
            .unwrap();
        assert!(kernel.dispatch.lock().unwrap().is_none());
        kernel
            .compose_linear_buffer(&source, &field, &mut output)
            .unwrap();
        assert_eq!(output, [[0.5, 0.125, 0.25, 1.0], [0.5; 4], [0.25; 4]]);
    }
}
