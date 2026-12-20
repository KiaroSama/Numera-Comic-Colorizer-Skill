use colorcore_rs::*;
use colorizer_gpu::*;

#[test]
fn budget_splits_and_rejects_oversize() {
    let p = compute_tile_plan(128, 32, 64, MemoryBudget { bytes: 8192 }).unwrap();
    assert_eq!((p.width, p.height, p.tile_bytes), (128, 1, 8192));
    assert!(compute_tile_plan(u32::MAX, u32::MAX, 64, MemoryBudget::default()).is_err());
    assert!(compute_tile_plan(1, 1, 64, MemoryBudget { bytes: 63 }).is_err());
    let (backend, info) = select_backend_for_api(
        DevicePreference::Cpu,
        MemoryBudget { bytes: 0 },
        GpuApi::Vulkan,
    )
    .unwrap();
    assert_eq!(backend.backend_name(), "cpu");
    assert_eq!(info.kind, AdapterKind::CpuOnly);
}

fn assert_multi_tile_parity(backend: &ComputeBackend, info: &BackendInfo) {
    eprintln!("{info:?}");
    if info.kind != AdapterKind::Hardware {
        assert!(info.fallback_reason.is_some());
        return;
    }
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        let (width, height, n) = (131, 9, 131 * 9);
        let bytes = (0..n * depth.bytes_per_pixel())
            .map(|i| (i * 71 % 256) as u8)
            .collect();
        let source = CanonicalImage::new(width, height, depth, bytes).unwrap();
        let p: Vec<_> = (0..n).map(|i| u8::from(i % 13 == 0)).collect();
        let masks = MaskBuffers {
            width,
            height,
            e: p.iter().map(|&v| 1 - v).collect(),
            u: vec![0; n],
            a: p.iter().map(|&v| 217 * (1 - v)).collect(),
            r: vec![1; n],
            p,
        };
        let mut plan = RegionColorPlan::default();
        plan.regions
            .insert(1, RegionColor::from_srgb([210, 180, 99]));
        let layer = build_region_flat_field(&masks, &plan).unwrap();
        let cpu = compose_page(
            &source,
            &masks,
            &layer,
            &ComposeOptions::default(),
            &CpuComputeKernel,
        )
        .unwrap();
        let gpu =
            compose_page(&source, &masks, &layer, &ComposeOptions::default(), backend).unwrap();
        assert_eq!(gpu.backend_used, "gpu");
        assert_eq!(
            (cpu.protected_changed_pixels, gpu.protected_changed_pixels),
            (0, 0)
        );
        let mut max_delta = 0;
        let rgb_bytes = 3 * depth.bytes_per_pixel() / 4;
        for i in 0..n {
            let a = cpu.image.pixel_bytes(i);
            let b = gpu.image.pixel_bytes(i);
            if masks.protected(i) {
                assert_eq!(b, source.pixel_bytes(i));
            } else {
                assert_eq!(&a[rgb_bytes..], &b[rgb_bytes..], "pixel {i} alpha");
                let (a, b) = (&a[..rgb_bytes], &b[..rgb_bytes]);
                let delta = match depth {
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
                .unwrap_or_default();
                assert!(delta <= 1, "pixel {i} differs by {delta}");
                max_delta = max_delta.max(delta);
            }
        }
        eprintln!("{depth:?} maximum editable channel difference: {max_delta}");
    }
}

#[test]
fn multi_tile_canonical_parity() {
    let (backend, info) =
        select_backend(DevicePreference::Auto, MemoryBudget { bytes: 8192 }).unwrap();
    if info.kind != AdapterKind::Hardware {
        assert!(select_backend(DevicePreference::Gpu, MemoryBudget::default()).is_err());
    }
    assert_multi_tile_parity(&backend, &info);
}

#[test]
fn multi_tile_vulkan_hardware_parity() {
    let (backend, info) = select_backend_for_api(
        DevicePreference::Auto,
        MemoryBudget { bytes: 8192 },
        GpuApi::Vulkan,
    )
    .unwrap();
    if info.kind == AdapterKind::Hardware {
        assert_eq!(info.backend, "Vulkan");
    }
    assert_multi_tile_parity(&backend, &info);
}
