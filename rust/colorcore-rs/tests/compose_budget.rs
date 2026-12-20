use std::cell::Cell;

use colorcore_rs::*;

#[test]
fn strip_plan_bounds_4k_scratch_and_rejects_insufficient_budgets() {
    let budget = ComposeBudget::default().max_working_bytes;
    let plan = plan_compose_strips(4096, 4096, BitDepth::Rgba8, budget).unwrap();
    assert!(plan.rows_per_strip < 4096);
    assert!(plan.working_bytes <= budget);
    assert!(plan.working_bytes < 832 * 1024 * 1024 / 20);
    assert_eq!(plan.output_bytes, 4096 * 4096 * 4);
    assert!(plan_compose_strips(4096, 4096, BitDepth::Rgba8, 4096 * 48 - 1).is_err());
    assert!(plan_compose_strips(0, 8, BitDepth::Rgba8, budget).is_err());
    assert!(plan_compose_strips(u32::MAX, u32::MAX, BitDepth::Rgba16, usize::MAX).is_err());
}

fn fixture(depth: BitDepth) -> (CanonicalImage, MaskBuffers, ColorLayer) {
    let (width, height) = (13, 11);
    let pixels = (width * height) as usize;
    let mut bytes = Vec::new();
    for i in 0..pixels {
        let rgb = match i {
            40 => [15, 15, 15, 173],
            53 => [45, 45, 45, 173],
            _ => [110 + i % 130, 155 + i % 64, 174 + i % 75, 160 + i % 76],
        };
        for channel in rgb {
            match depth {
                BitDepth::Rgba8 => bytes.push(channel as u8),
                BitDepth::Rgba16 => {
                    bytes.extend_from_slice(&((channel as u16) * 257).to_le_bytes())
                }
            }
        }
    }
    let source = CanonicalImage::new(width, height, depth, bytes).unwrap();
    let mut masks = MaskBuffers {
        width,
        height,
        p: vec![0; pixels],
        e: vec![255; pixels],
        u: vec![0; pixels],
        a: (0..pixels).map(|i| (127 + i % 129) as u8).collect(),
        r: vec![1; pixels],
    };
    for i in (0..pixels).step_by(11) {
        masks.e[i] = 0;
        masks.a[i] = 0;
        if i % 2 == 0 {
            masks.p[i] = 255;
        } else {
            masks.u[i] = 255;
        }
    }
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([110, 90, 70]));
    let layer = build_region_flat_field(&masks, &plan).unwrap();
    (source, masks, layer)
}

#[derive(Default)]
struct MeasuredKernel {
    calls: Cell<usize>,
    max_pixels: Cell<usize>,
    fail_second_strip: bool,
}

impl ComputeKernel for MeasuredKernel {
    fn backend_name(&self) -> &str {
        "measured"
    }

    fn permits_cpu_retry(&self) -> bool {
        self.fail_second_strip
    }

    fn compose_linear_buffer(
        &self,
        source: &[[f32; 4]],
        field: &[[f32; 4]],
        output: &mut [[f32; 4]],
    ) -> CoreResult<()> {
        self.calls.set(self.calls.get() + 1);
        self.max_pixels.set(self.max_pixels.get().max(source.len()));
        match (self.fail_second_strip, self.calls.get()) {
            (true, 1) => {
                output.fill([0.0; 4]);
                Ok(())
            }
            (true, _) => Err(CoreError::DeviceLost("test device".into())),
            (false, _) => CpuComputeKernel.compose_linear_buffer(source, field, output),
        }
    }
}

#[test]
fn tiny_strips_match_single_strip_bytes_and_coverage() {
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        let (source, masks, layer) = fixture(depth);
        let options = ComposeOptions {
            min_ink_visibility_contrast: 1.3,
            ..ComposeOptions::default()
        };
        let one_strip = ComposeBudget {
            max_working_bytes: usize::MAX,
        };
        let full = compose_page_with_budget(
            &source,
            &masks,
            &layer,
            &options,
            &CpuComputeKernel,
            one_strip,
        )
        .unwrap();
        assert!(full.editable_colored_pixels > 0);
        assert!(relative_luminance(full.image.linear_rgb(53)) > 0.02);
        let row_bytes = masks.width as usize * 48;
        for budget in [
            row_bytes,
            row_bytes * 4,
            ComposeBudget::default().max_working_bytes,
        ] {
            let configured = ComposeBudget {
                max_working_bytes: budget,
            };
            let kernel = MeasuredKernel::default();
            let tiled =
                compose_page_with_budget(&source, &masks, &layer, &options, &kernel, configured)
                    .unwrap();
            let rows = (budget / row_bytes).min(masks.height as usize);
            assert_eq!(kernel.calls.get(), (masks.height as usize).div_ceil(rows));
            assert_eq!(kernel.max_pixels.get(), rows * masks.width as usize);
            assert_eq!(tiled.image.bytes(), full.image.bytes());
            assert_eq!(tiled.editable_colored_pixels, full.editable_colored_pixels);
            assert_eq!(tiled.protected_changed_pixels, 0);
        }
    }
}

#[test]
fn late_device_loss_recomposes_every_strip_on_cpu() {
    let (source, masks, layer) = fixture(BitDepth::Rgba16);
    let options = ComposeOptions::default();
    let full = compose_page(&source, &masks, &layer, &options, &CpuComputeKernel).unwrap();
    let kernel = MeasuredKernel {
        fail_second_strip: true,
        ..MeasuredKernel::default()
    };
    let budget = ComposeBudget {
        max_working_bytes: masks.width as usize * 48,
    };
    let output =
        compose_page_with_budget(&source, &masks, &layer, &options, &kernel, budget).unwrap();
    assert_eq!(kernel.calls.get(), 2);
    assert_eq!(output.backend_used, "cpu (GPU device lost: test device)");
    assert_eq!(
        output.fallback_reason.as_deref(),
        Some("GPU device lost: test device")
    );
    assert_eq!(output.image.bytes(), full.image.bytes());
    assert_eq!(output.editable_colored_pixels, full.editable_colored_pixels);
}
