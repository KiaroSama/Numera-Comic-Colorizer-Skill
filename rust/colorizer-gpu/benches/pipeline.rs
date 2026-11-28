use colorcore_rs::{
    BitDepth, CanonicalImage, ComposeBudget, ComposeOptions, MaskBuffers, RegionColor,
    RegionColorPlan, build_region_flat_field, compose_page, plan_compose_strips,
};
use colorizer_gpu::{DevicePreference, MemoryBudget, select_backend};
use std::time::Instant;

#[test]
#[ignore = "benchmark timing run; execute with -- --ignored"]
fn pipeline_wall_time() {
    let budget = MemoryBudget::default();
    let gpu = select_backend(DevicePreference::Gpu, budget);
    let cpu = select_backend(DevicePreference::Cpu, budget).unwrap();
    if let Err(error) = &gpu {
        eprintln!("Hardware benchmark unavailable: {error}");
    }
    for (backend, info) in std::iter::once(&cpu).chain(gpu.as_ref().ok()) {
        for (w, h, pages) in [(256, 384, 1), (2048, 3072, 1), (2048, 3072, 4)] {
            let n = (w * h) as usize;
            let source = CanonicalImage::new(w, h, BitDepth::Rgba8, vec![220; n * 4]).unwrap();
            let masks = MaskBuffers {
                width: w,
                height: h,
                p: vec![0; n],
                e: vec![1; n],
                u: vec![0; n],
                a: vec![255; n],
                r: vec![1; n],
            };
            let mut plan = RegionColorPlan::default();
            plan.regions
                .insert(1, RegionColor::from_srgb([230, 145, 102]));
            let layer = build_region_flat_field(&masks, &plan).unwrap();
            let start = Instant::now();
            for _ in 0..pages {
                let output =
                    compose_page(&source, &masks, &layer, &ComposeOptions::default(), backend)
                        .unwrap();
                assert_eq!(output.editable_colored_pixels, n as u64);
                assert_eq!(output.protected_changed_pixels, 0);
            }
            let strip_plan = plan_compose_strips(
                w,
                h,
                BitDepth::Rgba8,
                ComposeBudget::default().max_working_bytes,
            )
            .unwrap();
            eprintln!(
                "{} | {:?} | {w}x{h} | {pages} page(s) | {:.2} ms | {} bytes strip scratch ({} rows) + {} bytes final image",
                info.adapter_name,
                info,
                start.elapsed().as_secs_f64() * 1000.0,
                strip_plan.working_bytes,
                strip_plan.rows_per_strip,
                strip_plan.output_bytes
            );
        }
    }
}
