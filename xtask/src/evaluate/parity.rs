use super::{Device, Result, require};
use colorcore_rs::{
    BitDepth, CanonicalImage, ComposeOptions, CpuComputeKernel, MaskBuffers, RegionColor,
    RegionColorPlan, build_region_flat_field, compose_page,
};
use colorizer_gpu::{
    AdapterKind, BackendInfo, ComputeBackend, DevicePreference, MemoryBudget, compute_tile_plan,
    select_backend,
};

const WIDTH: u32 = 131;
const HEIGHT: u32 = 9;
const BUDGET: MemoryBudget = MemoryBudget { bytes: 8192 };

fn max_difference(depth: BitDepth, a: &[u8], b: &[u8]) -> u16 {
    match depth {
        BitDepth::Rgba8 => a
            .iter()
            .zip(b)
            .map(|(&a, &b)| u16::from(a.abs_diff(b)))
            .max(),
        BitDepth::Rgba16 => a
            .as_chunks::<2>()
            .0
            .iter()
            .zip(b.as_chunks::<2>().0)
            .map(|(&a, &b)| u16::from_le_bytes(a).abs_diff(u16::from_le_bytes(b)))
            .max(),
    }
    .unwrap_or_default()
}

fn physical(info: &BackendInfo, runs: [&str; 2]) -> bool {
    info.kind == AdapterKind::Hardware
        && matches!(info.device_type.as_str(), "IntegratedGpu" | "DiscreteGpu")
        && matches!(info.backend.as_str(), "Dx12" | "Vulkan")
        && info.fallback_reason.is_none()
        && runs == ["gpu", "gpu"]
}

fn exercise(backend: &ComputeBackend, depth: BitDepth) -> Result<(String, String)> {
    let n = (WIDTH * HEIGHT) as usize;
    let mut pixels = Vec::with_capacity(n * depth.bytes_per_pixel());
    let mut masks = MaskBuffers {
        width: WIDTH,
        height: HEIGHT,
        p: vec![0; n],
        e: vec![0; n],
        u: vec![0; n],
        a: vec![0; n],
        r: vec![0; n],
    };
    for i in 0..n {
        let gray = match i % 13 {
            0 | 4 => 0,
            1 => 128,
            2 => 255,
            _ => 64 + (i * 71 % 192) as u8,
        };
        let alpha = 255 - (i % 61) as u8;
        for channel in [gray, gray, gray, alpha] {
            match depth {
                BitDepth::Rgba8 => pixels.push(channel),
                BitDepth::Rgba16 => pixels.extend((u16::from(channel) * 257).to_le_bytes()),
            }
        }
        match i % 13 {
            0 | 1 => masks.p[i] = 1,
            3 => masks.u[i] = 1,
            5 => {}
            _ => {
                masks.e[i] = 1;
                masks.a[i] = if i % 13 == 2 { 255 } else { 217 };
                masks.r[i] = 1;
            }
        }
    }
    let source = CanonicalImage::new(WIDTH, HEIGHT, depth, pixels)?;
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([200, 35, 60]));
    let layer = build_region_flat_field(&masks, &plan)?;
    let options = ComposeOptions::default();
    let cpu = compose_page(&source, &masks, &layer, &options, &CpuComputeKernel)?;
    let actual = compose_page(&source, &masks, &layer, &options, backend)?;
    let mut max_delta = 0;
    let mut protected = 0;
    let alpha = 3 * depth.bytes_per_pixel() / 4;
    for i in 0..n {
        let original = source.pixel_bytes(i);
        let reference = cpu.image.pixel_bytes(i);
        let sample = actual.image.pixel_bytes(i);
        if masks.protected(i) {
            require(
                reference == original && sample == original,
                "protected sample changed",
            )?;
            protected += 1;
        } else {
            require(
                reference[alpha..] == original[alpha..] && sample[alpha..] == original[alpha..],
                "alpha changed",
            )?;
            max_delta = max_delta.max(max_difference(depth, reference, sample));
        }
    }
    require(
        max_delta <= 1,
        "editable channel differs by more than one least-significant bit",
    )?;
    require(
        cpu.image.pixel_bytes(2) != source.pixel_bytes(2)
            && actual.image.pixel_bytes(2) != source.pixel_bytes(2)
            && cpu.image.pixel_bytes(4) == source.pixel_bytes(4)
            && actual.image.pixel_bytes(4) == source.pixel_bytes(4),
        "white interior was left blank or black ink changed",
    )?;
    let used = actual.backend_used;
    Ok((
        format!(
            "{depth:?} on {used}, {protected} protected samples exact, maximum editable difference {max_delta} LSB"
        ),
        used,
    ))
}

pub(super) struct Parity {
    pub(super) details: String,
    adapter: BackendInfo,
    // Actual compositor choices in RGBA8, RGBA16 order, including any device loss.
    runs: [String; 2],
}

impl Parity {
    pub(super) fn confirmed(&self) -> bool {
        physical(&self.adapter, [&self.runs[0], &self.runs[1]])
    }

    pub(super) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "adapter_name": self.adapter.adapter_name,
            "backend": self.adapter.backend,
            "driver": self.adapter.driver,
            "device_type": self.adapter.device_type,
            "kind": format!("{:?}", self.adapter.kind),
            "fallback_reason": self.adapter.fallback_reason,
            "runs": self.runs,
        })
    }
}

pub(super) fn raster_case(device: Device) -> Result<Parity> {
    let preference = match device {
        Device::Auto => DevicePreference::Auto,
        Device::Gpu => DevicePreference::Gpu,
        Device::Cpu => DevicePreference::Cpu,
    };
    require(
        compute_tile_plan(4, 1, 8, MemoryBudget { bytes: 7 }).is_err(),
        "tile budget accepted less than one pixel",
    )?;
    let tile = compute_tile_plan(WIDTH * HEIGHT, 1, 64, BUDGET)?;
    require(tile.width < WIDTH, "test budget permits a whole GPU row")?;
    let (backend, info) = select_backend(preference, BUDGET)?;
    let (eight, used8) = exercise(&backend, BitDepth::Rgba8)?;
    let (sixteen, used16) = exercise(&backend, BitDepth::Rgba16)?;
    let confirmed = physical(&info, [&used8, &used16]);
    if matches!(device, Device::Gpu) {
        require(
            confirmed,
            "a physical DX12 or Vulkan GPU must complete both passes",
        )?;
    }
    let result = if confirmed {
        "Physical GPU parity verified"
    } else {
        info.fallback_reason
            .as_deref()
            .unwrap_or("Physical GPU parity pending")
    };
    Ok(Parity {
        details: format!(
            "{result}. {} ({}), backend {}, driver {}. GPU budget {} bytes, at most {} pixels per tile for {WIDTH} x {HEIGHT}. {eight}. {sixteen}.",
            info.adapter_name,
            info.device_type,
            info.backend,
            if info.driver.is_empty() {
                "unreported"
            } else {
                info.driver.as_str()
            },
            BUDGET.bytes,
            tile.width
        ),
        adapter: info,
        runs: [used8, used16],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_limit_is_one_sample_unit_even_over_a_byte_boundary() {
        let check =
            |a: u16, b: u16| max_difference(BitDepth::Rgba16, &a.to_le_bytes(), &b.to_le_bytes());
        assert_eq!(check(255, 256), 1);
        assert_eq!(check(255, 257), 2);
        assert_eq!(check(0, 256), 256);
        assert_eq!(max_difference(BitDepth::Rgba8, &[3, 2], &[4, 0]), 2);
    }

    #[test]
    fn device_loss_and_virtual_adapters_cannot_confirm_physical_execution() {
        let mut info = BackendInfo {
            adapter_name: "fixture".into(),
            device_type: "DiscreteGpu".into(),
            driver: "test".into(),
            kind: AdapterKind::Hardware,
            fallback_reason: None,
            backend: "Dx12".into(),
        };
        assert!(physical(&info, ["gpu", "gpu"]));
        assert!(!physical(&info, ["gpu", "cpu (GPU device lost)"]));
        info.backend = "Vulkan".into();
        info.device_type = "IntegratedGpu".into();
        assert!(physical(&info, ["gpu", "gpu"]));
        info.device_type = "VirtualGpu".into();
        assert!(!physical(&info, ["gpu", "gpu"]));
        info.kind = AdapterKind::Software;
        assert!(!physical(&info, ["gpu", "gpu"]));
    }

    #[test]
    fn cpu_replays_both_depths_but_leaves_hardware_pending() {
        let proof = raster_case(Device::Cpu).unwrap();
        assert!(!proof.confirmed());
        let record = proof.report();
        assert_eq!(record["backend"], "CPU");
        assert_eq!(record["runs"], serde_json::json!(["cpu", "cpu"]));
        assert!(
            record["fallback_reason"]
                .as_str()
                .is_some_and(|why| !why.is_empty())
        );
        assert!(proof.details.contains("Rgba8") && proof.details.contains("Rgba16"));
    }
}
