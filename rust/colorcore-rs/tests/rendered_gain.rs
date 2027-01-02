use colorcore_rs::*;

fn pixel(depth: BitDepth, samples: [u16; 4]) -> CanonicalImage {
    let bytes = match depth {
        BitDepth::Rgba8 => samples
            .into_iter()
            .map(|value| ((u32::from(value) + 128) / 257) as u8)
            .collect(),
        BitDepth::Rgba16 => samples.into_iter().flat_map(u16::to_le_bytes).collect(),
    };
    CanonicalImage::new(1, 1, depth, bytes).unwrap()
}

fn rgba(rgb: [u8; 3], alpha: u8) -> [u16; 4] {
    [rgb[0], rgb[1], rgb[2], alpha].map(|value| u16::from(value) * 257)
}

fn masks(coverage: u8) -> MaskBuffers {
    MaskBuffers {
        width: 1,
        height: 1,
        p: vec![0],
        e: vec![1],
        u: vec![0],
        a: vec![coverage],
        r: vec![1],
    }
}

fn palette(rgb: [u8; 3]) -> RegionColorPlan {
    let mut plan = RegionColorPlan::default();
    plan.regions.insert(1, RegionColor::from_srgb(rgb));
    plan
}

#[test]
fn rendered_gain_is_not_hidden_by_clamped_palette_ratios() {
    let plan = palette([255; 3]);
    let t = CorrespondenceThresholds::default();
    for source_depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        for target_depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
            for (gray, brighter) in [(32, 40), (128, 200)] {
                for coverage in [1, 128, 255] {
                    let source = pixel(source_depth, rgba([gray; 3], 255));
                    let candidate = pixel(target_depth, rgba([brighter; 3], 255));
                    let masks = masks(coverage);
                    let proposal = check_proposal_spatial_correspondence(
                        &source, &candidate, &masks, &plan, &t,
                    )
                    .unwrap();
                    assert_eq!(proposal.region_color_outliers, 0);
                    let rendered =
                        check_spatial_correspondence(&source, &candidate, &masks, &plan, &t)
                            .unwrap();
                    assert_eq!(rendered.region_color_outliers, 1, "{rendered:?}");
                    assert!(!rendered.passed());
                }
            }
        }
    }
}

#[test]
fn encoded_baseline_allows_depth_conversion_but_not_the_next_code() {
    let t = CorrespondenceThresholds::default();
    let masks = masks(255);
    let plan = palette([255; 3]);
    for (source_depth, target_depth, samples, above) in [
        (BitDepth::Rgba16, BitDepth::Rgba8, 32_800, 129 * 257),
        (BitDepth::Rgba8, BitDepth::Rgba16, 128 * 257, 128 * 257 + 1),
    ] {
        let source = pixel(source_depth, [samples, samples, samples, u16::MAX]);
        let unchanged = pixel(target_depth, [128 * 257, 128 * 257, 128 * 257, u16::MAX]);
        let clean = check_spatial_correspondence(&source, &unchanged, &masks, &plan, &t).unwrap();
        assert!(clean.passed(), "{clean:?}");
        let brighter = pixel(target_depth, [above, above, above, u16::MAX]);
        let damaged = check_spatial_correspondence(&source, &brighter, &masks, &plan, &t).unwrap();
        assert_eq!(damaged.region_color_outliers, 1, "{damaged:?}");
    }
}

#[test]
fn legitimate_cpu_composition_never_exceeds_source_gain_limit() {
    let t = CorrespondenceThresholds::default();
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        for rgb in [[255; 3], [128, 180, 230], [20, 40, 60], [0; 3]] {
            for color in [[255; 3], [230, 170, 110]] {
                for coverage in [0, 1, 128, 255] {
                    let source = pixel(depth, rgba(rgb, 200));
                    let masks = masks(coverage);
                    let plan = palette(color);
                    let layer = build_region_flat_field(&masks, &plan).unwrap();
                    let output = compose_page(
                        &source,
                        &masks,
                        &layer,
                        &ComposeOptions::default(),
                        &CpuComputeKernel,
                    )
                    .unwrap()
                    .image;
                    let clean =
                        check_spatial_correspondence(&source, &output, &masks, &plan, &t).unwrap();
                    assert!(
                        clean.passed(),
                        "{depth:?} {rgb:?} {color:?} {coverage}: {clean:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn gain_counts_once_and_respects_scope() {
    let t = CorrespondenceThresholds::default();
    let source = pixel(BitDepth::Rgba8, rgba([128; 3], 255));
    let brighter = pixel(BitDepth::Rgba8, rgba([200; 3], 255));
    let dark_plan = palette([50; 3]);
    let metrics =
        check_spatial_correspondence(&source, &brighter, &masks(255), &dark_plan, &t).unwrap();
    assert_eq!(metrics.region_color_outliers, 1);
    let white_plan = palette([255; 3]);
    let unplanned = RegionColorPlan::default();
    let mut protected = masks(0);
    protected.p[0] = 255;
    protected.e[0] = 0;
    for (m, plan, count) in [
        (masks(0), &white_plan, 1),
        (protected, &white_plan, 1),
        (masks(255), &unplanned, 0),
    ] {
        let metrics = check_spatial_correspondence(&source, &brighter, &m, plan, &t).unwrap();
        assert_eq!(metrics.region_color_outliers, 0);
        assert_eq!(metrics.protected_changed_pixels, count);
    }
    let transparent_source = pixel(BitDepth::Rgba8, rgba([128; 3], 0));
    let transparent_brighter = pixel(BitDepth::Rgba8, rgba([200; 3], 0));
    let metrics = check_spatial_correspondence(
        &transparent_source,
        &transparent_brighter,
        &masks(255),
        &white_plan,
        &t,
    )
    .unwrap();
    assert_eq!(metrics.region_color_outliers, 0);
}
