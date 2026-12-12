use crate::{MemoryBudget, compute_tile_plan};
use colorcore_rs::{ComputeKernel, CoreError, CoreResult};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use wgpu::util::DeviceExt;

pub struct GpuComputeKernel {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    budget: MemoryBudget,
    retry: bool,
    lost: Arc<AtomicBool>,
    dispatch: Mutex<()>,
}
impl GpuComputeKernel {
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
            dispatch: Mutex::new(()),
        })
    }
    fn tile(
        &self,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        let device = &self.device;
        let input = |bytes| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytes,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let size = std::mem::size_of_val(source) as u64;
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let source = input(bytemuck::cast_slice(source));
        let field = input(bytemuck::cast_slice(field));
        let result = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let staging = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[&source, &field, &result]
                .map(|b| b.as_entire_binding())
                .into_iter()
                .enumerate()
                .map(|(i, resource)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource,
                })
                .collect::<Vec<_>>(),
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((output.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&result, 0, &staging, 0, size);
        let submission = checked_submission(self.queue.submit([encoder.finish()]), &self.lost)?;
        let (send, receive) = std::sync::mpsc::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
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
        let view = staging.slice(..).get_mapped_range().map_err(backend)?;
        bytemuck::cast_slice_mut(output).copy_from_slice(&view);
        drop(view);
        staging.unmap();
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
        let _lock = self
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
        let tile = compute_tile_plan(width, 1, 64, budget)?.width as usize;
        let result = source
            .chunks(tile)
            .zip(field.chunks(tile))
            .zip(output.chunks_mut(tile))
            .try_for_each(|((s, f), o)| self.tile(s, f, o));
        if result.is_err() {
            output.fill([0.0; 4]);
        }
        result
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
        let kernel = GpuComputeKernel::new(&adapter, MemoryBudget { bytes: 128 }, false).unwrap();
        let source = [[1.0, 0.5, 0.25, 1.0], [0.5; 4], [0.25; 4]];
        let field = [[0.5, 0.25, 1.0, 1.0], [1.0; 4], [0.0; 4]];
        let mut output = [[-1.0; 4]; 3];
        kernel
            .compose_linear_buffer(&source, &field, &mut output)
            .unwrap();
        assert_eq!(output, [[0.5, 0.125, 0.25, 1.0], [0.5; 4], [0.25; 4]]);
    }
}
