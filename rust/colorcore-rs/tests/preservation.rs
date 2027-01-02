use colorcore_rs::*;
use proptest::prelude::*;

proptest! {
    #[test]
    fn protected_bytes_survive(bits in any::<bool>(), pixels in prop::collection::vec((any::<[u8; 8]>(), 0u8..4, any::<u8>(), any::<u16>()), 1..64), color in any::<[u8; 3]>()) {
        let depth = if bits { BitDepth::Rgba16 } else { BitDepth::Rgba8 };
        let stride = depth.bytes_per_pixel();
        let mut masks = MaskBuffers { width: pixels.len() as u32, height: 1, p: vec![], e: vec![], u: vec![], a: vec![], r: vec![] };
        let mut plan = RegionColorPlan::default();
        let mut bytes = Vec::new();
        for &(pixel, state, alpha, region) in &pixels {
            bytes.extend_from_slice(&pixel[..stride]);
            masks.p.push(u8::from(state == 0));
            masks.e.push(u8::from(state == 1));
            masks.u.push(u8::from(state == 2));
            masks.a.push(if state == 1 { alpha } else { 0 });
            masks.r.push(region);
            plan.regions.insert(region, RegionColor::from_srgb(color));
        }
        let source = CanonicalImage::new(masks.width, 1, depth, bytes).unwrap();
        let layer = build_region_flat_field(&masks, &plan).unwrap();
        let page = compose_page(&source, &masks, &layer, &ComposeOptions::default(), &CpuComputeKernel).unwrap();
        prop_assert_eq!(page.protected_changed_pixels, 0);
        for (i, &(_, state, _, _)) in pixels.iter().enumerate() {
            if state != 1 { prop_assert_eq!(source.pixel_bytes(i), page.image.pixel_bytes(i)); }
        }
    }
}

fn fixture(gray: &[u8]) -> (CanonicalImage, MaskBuffers, RegionColorPlan) {
    let w = gray.len() as u32;
    let source = CanonicalImage::new(
        w,
        1,
        BitDepth::Rgba8,
        gray.iter().flat_map(|&x| [x, x, x, 255]).collect(),
    )
    .unwrap();
    let masks = MaskBuffers {
        width: w,
        height: 1,
        p: vec![0; gray.len()],
        e: vec![1; gray.len()],
        u: vec![0; gray.len()],
        a: vec![255; gray.len()],
        r: vec![1; gray.len()],
    };
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([230, 170, 110]));
    (source, masks, plan)
}

#[test]
fn rendered_correspondence_preserves_zero_coverage_and_alpha() {
    let mut masks = fixture(&[180; 3]).1;
    masks.p[0] = 255;
    masks.e[0] = 0;
    masks.a[0] = 0;
    masks.a[1] = 0;
    masks.r[0] = 0;
    let mut plan = RegionColorPlan::default();
    plan.regions.insert(1, RegionColor::from_srgb([255; 3]));
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        let image = |samples: [u8; 12]| {
            let bytes = match depth {
                BitDepth::Rgba8 => samples.to_vec(),
                BitDepth::Rgba16 => samples
                    .into_iter()
                    .flat_map(|v| (u16::from(v) * 257).to_le_bytes())
                    .collect(),
            };
            CanonicalImage::new(3, 1, depth, bytes).unwrap()
        };
        let source = image([180, 180, 180, 255, 180, 180, 180, 255, 180, 180, 180, 255]);
        let proposal = image([180, 180, 180, 255, 120, 180, 180, 255, 180, 180, 180, 255]);
        let proposal_metrics = check_proposal_spatial_correspondence(
            &source,
            &proposal,
            &masks,
            &plan,
            &CorrespondenceThresholds::default(),
        )
        .unwrap();
        assert_eq!(proposal_metrics.protected_changed_pixels, 0);
        let mut rendered_bytes = proposal.bytes().to_vec();
        // Decrement the least significant native alpha sample, even in RGBA16.
        rendered_bytes[11 * depth.bytes_per_pixel() / 4] -= 1;
        let rendered = CanonicalImage::new(3, 1, depth, rendered_bytes).unwrap();
        let metrics = check_spatial_correspondence(
            &source,
            &rendered,
            &masks,
            &plan,
            &CorrespondenceThresholds::default(),
        )
        .unwrap();
        assert_eq!(metrics.protected_changed_pixels, 2);
        assert_eq!(
            count_protected_pixel_diffs(&source, &rendered, &masks).unwrap(),
            2
        );
        assert_eq!(
            protected_pixel_diffs(&source, &rendered, &masks)
                .unwrap()
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(!metrics.passed());
        assert_eq!(
            count_protected_pixel_diffs(&source, &source, &masks).unwrap(),
            0
        );
        assert_eq!(
            protected_pixel_diffs(&source, &source, &masks)
                .unwrap()
                .next(),
            None
        );
        let wrong_size = CanonicalImage::new(1, 1, depth, source.pixel_bytes(0).to_vec()).unwrap();
        assert!(protected_pixel_diffs(&source, &wrong_size, &masks).is_err());
    }
}

#[test]
fn proposal_protected_alpha_must_survive_depth_conversion() {
    let (source, mut masks, plan) = fixture(&[180]);
    masks.p[0] = 255;
    masks.e[0] = 0;
    masks.a[0] = 0;
    masks.r[0] = 0;
    let image16 = |alpha: u16| {
        CanonicalImage::new(
            1,
            1,
            BitDepth::Rgba16,
            [180 * 257u16, 180 * 257, 180 * 257, alpha]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        )
        .unwrap()
    };
    for (alpha, expected) in [(u16::MAX, 0), (u16::MAX - 100, 0), (0, 1)] {
        let metrics = check_proposal_spatial_correspondence(
            &source,
            &image16(alpha),
            &masks,
            &plan,
            &CorrespondenceThresholds::default(),
        )
        .unwrap();
        assert_eq!(metrics.protected_changed_pixels, expected);
    }
}

#[test]
fn native_screentone_energy_uses_the_encoded_bit_depth_and_detects_flattening() {
    let (eight_bit, masks, mut plan) = fixture(&[226, 231, 236, 226, 231, 236, 226, 231]);
    plan.regions
        .insert(1, RegionColor::from_srgb([50, 154, 60]));
    let sixteen_bit = CanonicalImage::new(
        eight_bit.width(),
        eight_bit.height(),
        BitDepth::Rgba16,
        eight_bit
            .bytes()
            .iter()
            .flat_map(|&v| (u16::from(v) * 257).to_le_bytes())
            .collect(),
    )
    .unwrap();
    let limits = CorrespondenceThresholds {
        maximum_energy_drift: 0.05,
        ..Default::default()
    };
    let layer = build_region_flat_field(&masks, &plan).unwrap();
    for source in [eight_bit, sixteen_bit] {
        let output = compose_page(
            &source,
            &masks,
            &layer,
            &ComposeOptions::default(),
            &CpuComputeKernel,
        )
        .unwrap()
        .image;
        let clean = check_spatial_correspondence(&source, &output, &masks, &plan, &limits).unwrap();
        assert!(
            clean.screentone_energy_drift < 0.000_01 && !clean.screentone_drift_exceeded,
            "{clean:?}"
        );
        let flattened = CanonicalImage::new(
            source.width(),
            source.height(),
            source.bit_depth(),
            output.pixel_bytes(0).repeat(source.width() as usize),
        )
        .unwrap();
        let damaged =
            check_spatial_correspondence(&source, &flattened, &masks, &plan, &limits).unwrap();
        assert!(
            damaged.screentone_drift_exceeded && damaged.screentone_energy_drift > 0.05,
            "{damaged:?}"
        );
    }
}

#[test]
fn white_colors_while_ink_and_gray_edges_never_lighten() {
    let (source, mut masks, plan) = fixture(&[255, 0, 110, 0, 140, 0, 180]);
    masks.a[2] = 128;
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
    assert_eq!(output.pixel_bytes(0), &[230, 170, 110, 255]);
    for i in [1, 3, 5] {
        assert_eq!(output.pixel_bytes(i), source.pixel_bytes(i));
    }
    assert!(output.pixel_bytes(2)[..3].iter().all(|&v| v <= 110));

    transparent_ink::check_composition();
}

#[test]
fn reg_partial_coverage() {
    let (source, mut masks, plan) = fixture(&[255, 255, 255, 180, 180, 180]);
    masks.a = vec![0, 128, 255, 0, 128, 255];
    let sixteen = CanonicalImage::new(
        source.width(),
        source.height(),
        BitDepth::Rgba16,
        source
            .bytes()
            .iter()
            .flat_map(|&v| (u16::from(v) * 257).to_le_bytes())
            .collect(),
    )
    .unwrap();
    let layer = build_region_flat_field(&masks, &plan).unwrap();
    for source in [source, sixteen] {
        let image = compose_page(
            &source,
            &masks,
            &layer,
            &ComposeOptions::default(),
            &CpuComputeKernel,
        )
        .unwrap()
        .image;
        let thresholds = CorrespondenceThresholds::default();
        let clean =
            check_spatial_correspondence(&source, &image, &masks, &plan, &thresholds).unwrap();
        assert!(clean.passed(), "{clean:?}");
        let mut wrong = image.bytes().to_vec();
        let stride = source.bit_depth().bytes_per_pixel();
        let misplaced = match source.bit_depth() {
            BitDepth::Rgba8 => vec![20, 40, 250, 255],
            BitDepth::Rgba16 => [20u8, 40, 250, 255]
                .into_iter()
                .flat_map(|v| (u16::from(v) * 257).to_le_bytes())
                .collect(),
        };
        wrong[stride..2 * stride].copy_from_slice(&misplaced);
        let wrong = CanonicalImage::new(source.width(), source.height(), source.bit_depth(), wrong)
            .unwrap();
        let damaged =
            check_spatial_correspondence(&source, &wrong, &masks, &plan, &thresholds).unwrap();
        assert!(
            damaged.novel_chromatic_edges > 0 || damaged.region_color_outliers > 0,
            "{damaged:?}"
        );
        assert!(damaged.structure_edge_mismatches > 0, "{damaged:?}");
    }
}

#[test]
fn smooth_proposal_retains_one_copy_of_source_tone() {
    let (source, masks, plan) = fixture(&[160, 220, 160, 220, 160, 220, 160, 220, 160]);
    let expected = |i| [0.42 + i as f32 * 0.04, 0.26, 0.16];
    let candidate = CanonicalImage::new(
        9,
        1,
        BitDepth::Rgba8,
        (0..9)
            .flat_map(|i| {
                let [r, g, b] = expected(i).map(|v| linear_to_srgb_u8(v * source.linear_rgb(i)[0]));
                [r, g, b, 255]
            })
            .collect(),
    )
    .unwrap();
    let layer = extract_smooth_field(
        &source,
        &candidate,
        &masks,
        &plan,
        &SmoothFieldConfig::default(),
    )
    .unwrap();
    let output = compose_page(
        &source,
        &masks,
        &layer,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    for i in 1..8 {
        let s = source.linear_rgb(i)[0];
        assert!((output.linear_rgb(i)[0] - s * expected(i)[0]).abs() < 0.012);
        assert!((output.linear_rgb(i)[0] - s * s * expected(i)[0]).abs() > 0.04);
    }
    assert!(layer.field_linear_rgb[7][0] - layer.field_linear_rgb[1][0] > 0.19);
    smooth_proposal_ignores_fully_transparent_samples();
}

fn smooth_proposal_ignores_fully_transparent_samples() {
    let (_, masks, mut plan) = fixture(&[255; 2]);
    plan.regions.insert(1, RegionColor::from_srgb([170; 3]));
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        let max = match depth {
            BitDepth::Rgba8 => u16::from(u8::MAX),
            BitDepth::Rgba16 => u16::MAX,
        };
        let pair = |gray: [u8; 2], alpha: u16| {
            let samples = [
                (u16::from(gray[0]) * (max / 255), max),
                (u16::from(gray[1]) * (max / 255), alpha),
            ];
            let bytes = match depth {
                BitDepth::Rgba8 => samples
                    .into_iter()
                    .flat_map(|(rgb, a)| [rgb as u8, rgb as u8, rgb as u8, a as u8])
                    .collect(),
                BitDepth::Rgba16 => samples
                    .into_iter()
                    .flat_map(|(rgb, a)| [rgb, rgb, rgb, a].into_iter().flat_map(u16::to_le_bytes))
                    .collect(),
            };
            CanonicalImage::new(2, 1, depth, bytes).unwrap()
        };
        // Keep manual coverage positive at both pixels. Only a zero native
        // source or proposal alpha should invalidate the second ratio.
        for (source_alpha, candidate_alpha) in [(0, max), (max, 0), (0, 0), (1, 1), (max, max)] {
            let source = pair([255; 2], source_alpha);
            let uniform = pair([170; 2], candidate_alpha);
            let shifted = pair([170, 185], candidate_alpha);
            let extract = |candidate: &CanonicalImage| {
                extract_smooth_field(
                    &source,
                    candidate,
                    &masks,
                    &plan,
                    &SmoothFieldConfig::default(),
                )
                .unwrap()
            };
            let (baseline, altered) = (extract(&uniform), extract(&shifted));
            let render = |layer: &ColorLayer| {
                compose_page(
                    &source,
                    &masks,
                    layer,
                    &ComposeOptions::default(),
                    &CpuComputeKernel,
                )
                .unwrap()
                .image
            };
            let (before, after) = (render(&baseline), render(&altered));
            assert_eq!(baseline.alpha, altered.alpha);
            if source_alpha == 0 || candidate_alpha == 0 {
                assert_eq!(baseline.field_linear_rgb[0], altered.field_linear_rgb[0]);
                assert_eq!(before.pixel_bytes(0), after.pixel_bytes(0));
            } else {
                assert!(altered.field_linear_rgb[0][0] - baseline.field_linear_rgb[0][0] > 0.02);
                assert_ne!(before.pixel_bytes(0), after.pixel_bytes(0));
            }
        }
    }
}

#[test]
fn black_material_cannot_pass_correspondence_after_erasing_gray_detail() {
    let (source, mut masks, mut plan) = fixture(&[64, 128, 192, 128]);
    masks.p.fill(0);
    masks.e.fill(255);
    masks.a.fill(255);
    masks.r.fill(1);
    plan.regions.insert(1, RegionColor::from_srgb([0; 3]));
    let output = compose_page(
        &source,
        &masks,
        &build_region_flat_field(&masks, &plan).unwrap(),
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    assert_eq!(output.pixel_bytes(2), &[0, 0, 0, 255]);
    let report = check_spatial_correspondence(
        &source,
        &output,
        &masks,
        &plan,
        &CorrespondenceThresholds::default(),
    )
    .unwrap();
    assert!(report.screentone_drift_exceeded, "{report:?}");
    assert!(report.ink_detail_losses > 0 && report.structure_edge_mismatches > 0);
    assert!(!report.passed());
}

fn linear_ramp_image(pixels: impl IntoIterator<Item = [f32; 3]>) -> CanonicalImage {
    linear_image(96, 1, pixels)
}

fn linear_image(
    width: u32,
    height: u32,
    pixels: impl IntoIterator<Item = [f32; 3]>,
) -> CanonicalImage {
    CanonicalImage::new(
        width,
        height,
        BitDepth::Rgba16,
        pixels
            .into_iter()
            .flat_map(|rgb| {
                rgb.map(|v| (linear_to_srgb_f32(v) * 65_535.0).round() as u16)
                    .into_iter()
                    .chain([u16::MAX])
                    .flat_map(u16::to_le_bytes)
            })
            .collect(),
    )
    .unwrap()
}

#[test]
fn smooth_field_cannot_cancel_broad_source_shading() {
    let (_, masks, plan) = fixture(&[128; 96]);
    let source = linear_ramp_image((0..96).map(|i| [0.4 + 0.1 * i as f32 / 95.0; 3]));
    let flat = linear_ramp_image([[0.27, 0.18, 0.135]; 96]);
    let thresholds = CorrespondenceThresholds::default();
    let report = check_spatial_correspondence(&source, &flat, &masks, &plan, &thresholds).unwrap();
    assert!(
        report.structure_edge_mismatches > 0 && report.screentone_drift_exceeded,
        "{report:?}"
    );
    assert!(!report.passed());

    let layer =
        extract_smooth_field(&source, &flat, &masks, &plan, &SmoothFieldConfig::default()).unwrap();
    let output = compose_page(
        &source,
        &masks,
        &layer,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    let span = relative_luminance(output.linear_rgb(95)) - relative_luminance(output.linear_rgb(0));
    assert!(span > 0.025, "{span}");
}

const LOCAL_FACTOR: [f32; 3] = [0.6, 0.4, 0.3];

#[path = "support/preservation_local.rs"]
mod preservation_local;
#[path = "support/transparent_ink.rs"]
mod transparent_ink;
