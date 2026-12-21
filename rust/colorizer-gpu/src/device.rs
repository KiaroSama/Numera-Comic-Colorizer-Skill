use crate::{GpuComputeKernel, MemoryBudget};
use colorcore_rs::{ComputeKernel, CoreError, CoreResult, CpuComputeKernel};
use std::sync::Mutex;

static INITIALIZATION: Mutex<()> = Mutex::new(());
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevicePreference {
    Auto,
    Gpu,
    Cpu,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    Hardware,
    Software,
    CpuOnly,
}
#[derive(Clone, Debug)]
pub struct BackendInfo {
    pub adapter_name: String,
    pub backend: String,
    pub driver: String,
    pub device_type: String,
    pub kind: AdapterKind,
    pub fallback_reason: Option<String>,
}
pub enum ComputeBackend {
    Gpu(GpuComputeKernel),
    Cpu(CpuComputeKernel),
}
impl ComputeKernel for ComputeBackend {
    fn backend_name(&self) -> &str {
        match self {
            Self::Gpu(k) => k.backend_name(),
            Self::Cpu(k) => k.backend_name(),
        }
    }
    fn compose_linear_buffer(
        &self,
        s: &[[f32; 4]],
        f: &[[f32; 4]],
        o: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        match self {
            Self::Gpu(k) => k.compose_linear_buffer(s, f, o),
            Self::Cpu(k) => k.compose_linear_buffer(s, f, o),
        }
    }
    fn permits_cpu_retry(&self) -> bool {
        matches!(self, Self::Gpu(k) if k.permits_cpu_retry())
    }
}
/// Preferred graphics API when probing hardware adapters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuApi {
    Auto,
    Dx12,
    Vulkan,
}

pub fn select_backend(
    preference: DevicePreference,
    budget: MemoryBudget,
) -> CoreResult<(ComputeBackend, BackendInfo)> {
    select_backend_for_api(preference, budget, GpuApi::Auto)
}

pub fn select_backend_for_api(
    preference: DevicePreference,
    budget: MemoryBudget,
    api: GpuApi,
) -> CoreResult<(ComputeBackend, BackendInfo)> {
    if preference == DevicePreference::Cpu {
        return Ok(cpu("CPU explicitly selected", AdapterKind::CpuOnly));
    }
    let _lock = INITIALIZATION
        .lock()
        .map_err(|_| CoreError::Backend("GPU initialization lock poisoned".into()))?;
    let supported = wgpu::Backends::DX12 | wgpu::Backends::VULKAN;
    let backends = match api {
        GpuApi::Dx12 => wgpu::Backends::DX12,
        GpuApi::Vulkan => wgpu::Backends::VULKAN,
        GpuApi::Auto => wgpu::Backends::from_env()
            .map(|env| env & supported)
            .filter(|b| !b.is_empty())
            .unwrap_or(supported),
    };
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    let instance = wgpu::Instance::new(desc);
    let mut adapters = pollster::block_on(instance.enumerate_adapters(backends));
    adapters.sort_by_key(|a| match (a.get_info().device_type, a.get_info().backend) {
        (wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12) => 0,
        (wgpu::DeviceType::DiscreteGpu, _) => 1,
        (wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::VirtualGpu, _) => 2,
        _ => 3,
    });
    let mut software = false;
    let mut failures = Vec::new();
    for adapter in adapters {
        let info = adapter.get_info();
        if !matches!(
            info.device_type,
            wgpu::DeviceType::DiscreteGpu
                | wgpu::DeviceType::IntegratedGpu
                | wgpu::DeviceType::VirtualGpu
        ) {
            software |= info.device_type == wgpu::DeviceType::Cpu;
            continue;
        }
        match GpuComputeKernel::new(&adapter, budget, preference == DevicePreference::Auto) {
            Ok(kernel) => {
                return Ok((
                    ComputeBackend::Gpu(kernel),
                    BackendInfo {
                        adapter_name: info.name,
                        backend: format!("{:?}", info.backend),
                        driver: format!("{} {}", info.driver, info.driver_info)
                            .trim()
                            .into(),
                        device_type: format!("{:?}", info.device_type),
                        kind: AdapterKind::Hardware,
                        fallback_reason: None,
                    },
                ));
            }
            Err(error) => failures.push(format!("{}: {error}", info.name)),
        }
    }
    backend_after_discovery_failure(preference, software, &failures)
}

/// Resolve a completed discovery with no usable hardware adapter.
pub fn backend_after_discovery_failure(
    preference: DevicePreference,
    software: bool,
    failures: &[String],
) -> CoreResult<(ComputeBackend, BackendInfo)> {
    if preference == DevicePreference::Cpu {
        return Ok(cpu("CPU explicitly selected", AdapterKind::CpuOnly));
    }
    let reason = if !failures.is_empty() {
        failures.join("; ")
    } else if software {
        "Only software GPU adapters found".into()
    } else {
        "No hardware DX12 or Vulkan GPU found".into()
    };
    if preference == DevicePreference::Gpu {
        return Err(CoreError::Backend(reason));
    }
    tracing::warn!(reason = %reason, "Using CPU composition");
    Ok(cpu(
        &reason,
        if software {
            AdapterKind::Software
        } else {
            AdapterKind::CpuOnly
        },
    ))
}
fn cpu(reason: &str, kind: AdapterKind) -> (ComputeBackend, BackendInfo) {
    (
        ComputeBackend::Cpu(CpuComputeKernel),
        BackendInfo {
            adapter_name: "CPU".into(),
            backend: "CPU".into(),
            driver: String::new(),
            device_type: "CPU".into(),
            kind,
            fallback_reason: Some(reason.into()),
        },
    )
}
