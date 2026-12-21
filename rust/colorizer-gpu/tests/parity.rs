use colorcore_rs::*;
use colorizer_gpu::*;

#[test]
fn reg_gpu_runtime_late_failure() {
    use std::cell::Cell;
    struct FailSecond {
        calls: Cell<usize>,
        auto: bool,
    }
    impl ComputeKernel for FailSecond {
        fn backend_name(&self) -> &str {
            "gpu"
        }
        fn permits_cpu_retry(&self) -> bool {
            self.auto
        }
        fn compose_linear_buffer(
            &self,
            source: &[[f32; 4]],
            field: &[[f32; 4]],
            output: &mut [[f32; 4]],
        ) -> CoreResult<()> {
            let calls = self.calls.get() + 1;
            self.calls.set(calls);
            if calls == 2 {
                output.fill([0.0; 4]);
                return Err(CoreError::DeviceLost("injected later tile failure".into()));
            }
            CpuComputeKernel.compose_linear_buffer(source, field, output)
        }
    }
    let source = CanonicalImage::new(4, 3, BitDepth::Rgba8, vec![255; 48]).unwrap();
    let masks = MaskBuffers {
        width: 4,
        height: 3,
        p: vec![0; 12],
        e: vec![1; 12],
        u: vec![0; 12],
        a: vec![255; 12],
        r: vec![1; 12],
    };
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([230, 170, 110]));
    let layer = build_region_flat_field(&masks, &plan).unwrap();
    let budget = ComposeBudget {
        max_working_bytes: 4 * COMPOSE_STRIP_BYTES_PER_PIXEL,
    };
    let compose = |kernel: &dyn ComputeKernel| {
        compose_page_with_budget(
            &source,
            &masks,
            &layer,
            &ComposeOptions::default(),
            kernel,
            budget,
        )
    };
    let cpu = compose(&CpuComputeKernel).unwrap();
    let auto = FailSecond {
        calls: Cell::new(0),
        auto: true,
    };
    let replay = compose(&auto).unwrap();
    assert_eq!(auto.calls.get(), 2);
    assert_eq!(replay.image.bytes(), cpu.image.bytes());
    let reason = "GPU device lost: injected later tile failure";
    assert_eq!(replay.backend_used, format!("cpu ({reason})"));
    assert_eq!(replay.fallback_reason.as_deref(), Some(reason));
    let forced = FailSecond {
        calls: Cell::new(0),
        auto: false,
    };
    assert!(matches!(compose(&forced), Err(CoreError::DeviceLost(_))));
    assert_eq!(forced.calls.get(), 2);
}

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
