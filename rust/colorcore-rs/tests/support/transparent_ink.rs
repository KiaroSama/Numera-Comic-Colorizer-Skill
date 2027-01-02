use super::*;

pub(super) fn check_composition() {
    // An invisible black neighbor is not ink. Native nonzero alpha,
    // even the least significant 16-bit sample, still counts as ink.
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        for reverse in [false, true] {
            let hidden = if reverse { 1 } else { 0 };
            let visible = 1 - hidden;
            let mut masks = fixture(&[128; 2]).1;
            masks.p[hidden] = 255;
            masks.e[hidden] = 0;
            masks.a[hidden] = 0;
            masks.r[hidden] = 0;
            let mut plan = RegionColorPlan::default();
            plan.regions.insert(1, RegionColor::from_srgb([30; 3]));
            let layer = build_region_flat_field(&masks, &plan).unwrap();
            let render = |gray: u16, alpha: u16| {
                let max = match depth {
                    BitDepth::Rgba8 => 255,
                    BitDepth::Rgba16 => 65535,
                };
                let gray128 = 128 * (max / 255);
                let mut samples = [[gray128, gray128, gray128, max]; 2];
                samples[hidden] = [gray, gray, gray, alpha];
                let bytes = samples
                    .into_iter()
                    .flatten()
                    .flat_map(|v| match depth {
                        BitDepth::Rgba8 => vec![v as u8],
                        BitDepth::Rgba16 => v.to_le_bytes().to_vec(),
                    })
                    .collect();
                let source = CanonicalImage::new(2, 1, depth, bytes).unwrap();
                assert_eq!(source.alpha_is_zero(hidden), alpha == 0);
                assert!(!source.alpha_is_zero(visible));
                let composed = compose_page(
                    &source,
                    &masks,
                    &layer,
                    &ComposeOptions::default(),
                    &CpuComputeKernel,
                )
                .unwrap();
                assert_eq!(composed.protected_changed_pixels, 0);
                assert_eq!(
                    composed.image.pixel_bytes(hidden),
                    source.pixel_bytes(hidden)
                );
                assert_eq!(
                    &composed.image.pixel_bytes(visible)[depth.bytes_per_pixel() * 3 / 4..],
                    &source.pixel_bytes(visible)[depth.bytes_per_pixel() * 3 / 4..]
                );
                composed.image.pixel_bytes(visible).to_vec()
            };
            let max = match depth {
                BitDepth::Rgba8 => 255,
                BitDepth::Rgba16 => 65535,
            };
            let dark = render(0, 0);
            assert_eq!(dark, render(max, 0));
            let opaque_ink = render(0, max);
            assert_ne!(dark, opaque_ink);
            assert_eq!(render(0, 1), opaque_ink);
        }
    }
}
