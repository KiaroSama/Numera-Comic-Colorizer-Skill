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

fn local_ramp(variant: impl Fn(u32, f32) -> [f32; 3]) -> CanonicalImage {
    linear_image(
        384,
        8,
        (0..8).flat_map(|_| 0..384).map(|x| {
            let y = if x < 96 {
                0.4 + 0.1 * x as f32 / 95.0
            } else {
                0.5 + 0.4 * (x - 96) as f32 / 287.0
            };
            variant(x, y)
        }),
    )
}

fn local_ramp_inputs() -> (CanonicalImage, MaskBuffers, RegionColorPlan) {
    let (_, mut masks, mut plan) = fixture(&[128; 384 * 8]);
    (masks.width, masks.height) = (384, 8);
    plan.regions.get_mut(&1).unwrap().linear_factor = LOCAL_FACTOR;
    (local_ramp(|_, y| [y; 3]), masks, plan)
}

fn flattened_local_ramp() -> CanonicalImage {
    local_ramp(|x, y| LOCAL_FACTOR.map(|f| f * if x < 96 { 0.45 } else { y }))
}

fn compose_smooth(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
) -> CanonicalImage {
    let layer = extract_smooth_field(
        source,
        candidate,
        masks,
        plan,
        &SmoothFieldConfig::default(),
    )
    .unwrap();
    compose_page(
        source,
        masks,
        &layer,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image
}

#[test]
fn smooth_field_preserves_local_source_shading() {
    let (source, masks, plan) = local_ramp_inputs();
    let output = compose_smooth(&source, &flattened_local_ramp(), &masks, &plan);
    let span = |image: &CanonicalImage| {
        relative_luminance(image.linear_rgb(87)) - relative_luminance(image.linear_rgb(8))
    };
    let baseline = span(&source) * relative_luminance(LOCAL_FACTOR);
    let retained = span(&output);
    assert!(
        retained > 0.6 * baseline,
        "output {retained}, baseline {baseline}"
    );
    let report = check_spatial_correspondence(
        &source,
        &output,
        &masks,
        &plan,
        &CorrespondenceThresholds::default(),
    )
    .unwrap();
    assert!(report.passed(), "{report:?}");
}

#[test]
fn flattened_local_ramp_fails_direct_correspondence() {
    let (source, mut masks, plan) = local_ramp_inputs();
    let flattened = flattened_local_ramp();
    let transpose = |image: &CanonicalImage| {
        CanonicalImage::new(
            8,
            384,
            image.bit_depth(),
            (0..384)
                .flat_map(|x| (0..8).map(move |y| y * 384 + x))
                .flat_map(|i| image.pixel_bytes(i).iter().copied())
                .collect(),
        )
        .unwrap()
    };
    let vertical = (transpose(&source), transpose(&flattened));
    for (source, output) in [(source, flattened), vertical] {
        (masks.width, masks.height) = source.dimensions();
        let report = check_spatial_correspondence(
            &source,
            &output,
            &masks,
            &plan,
            &CorrespondenceThresholds::default(),
        )
        .unwrap();
        assert!(report.structure_edge_mismatches > 0, "{report:?}");
        assert!(!report.passed());
    }
}

#[test]
fn local_shading_guard_preserves_smooth_lighting_and_hue() {
    let (source, masks, plan) = local_ramp_inputs();
    let candidate = local_ramp(|x, y| {
        let t = x as f32 / 383.0;
        [0.57 + 0.06 * t, 0.38 + 0.04 * t, 0.34 - 0.05 * t].map(|f| f * y)
    });
    let output = compose_smooth(&source, &candidate, &masks, &plan);
    assert!((output.linear_rgb(14)[2] - candidate.linear_rgb(14)[2]).abs() < 0.001);
    assert!((output.linear_rgb(300)[0] - candidate.linear_rgb(300)[0]).abs() < 0.001);
    let report = check_spatial_correspondence(
        &source,
        &output,
        &masks,
        &plan,
        &CorrespondenceThresholds::default(),
    )
    .unwrap();
    assert!(report.passed(), "{report:?}");
}

#[test]
fn transforms_require_declared_uniform_in_bounds_geometry() {
    let (candidate, _, _) = fixture(&[10; 8]);
    assert!(
        validate_and_register_candidate((4, 1), &candidate, DeclaredTransform::Identity).is_err()
    );
    let proposal = CanonicalImage::new(10, 6, BitDepth::Rgba8, vec![210; 240]).unwrap();
    let transform = |pad_left, scale_y| DeclaredTransform::UniformScalePad {
        src_w: 4,
        src_h: 2,
        dst_w: 10,
        dst_h: 6,
        pad_left,
        pad_top: 1,
        scale_x: 2.0,
        scale_y,
    };
    assert!(validate_and_register_candidate((4, 2), &proposal, transform(1, 2.0)).is_ok());
    assert!(validate_and_register_candidate((4, 2), &proposal, transform(3, 2.0)).is_err());
    assert!(validate_and_register_candidate((4, 2), &proposal, transform(1, 1.6)).is_err());
}

#[test]
fn registration_accepts_f32_rounding_at_single_pixel_extent() {
    let proposal = CanonicalImage::new(1, 1, BitDepth::Rgba8, vec![210; 4]).unwrap();
    let transform = |scale: f32| DeclaredTransform::UniformScalePad {
        src_w: 25,
        src_h: 25,
        dst_w: 1,
        dst_h: 1,
        pad_left: 0,
        pad_top: 0,
        scale_x: f64::from(scale),
        scale_y: f64::from(scale),
    };
    let registered =
        validate_and_register_candidate((25, 25), &proposal, transform(1.0 / 25.0)).unwrap();
    assert_eq!(registered.bytes(), vec![210; 25 * 25 * 4]);
    assert!(validate_and_register_candidate((25, 25), &proposal, transform(0.03)).is_err());
}

#[test]
fn same_luminance_contour_is_detected() {
    let (mut source, mut masks, plan) = fixture(&[180; 8]);
    source = CanonicalImage::new(4, 2, source.bit_depth(), source.bytes().to_vec()).unwrap();
    masks.width = 4;
    masks.height = 2;
    let y = source.linear_rgb(0)[0];
    let altered = [y + 0.30, y - 0.30 * 0.2126 / 0.7152, y];
    let candidate = CanonicalImage::new(
        4,
        2,
        BitDepth::Rgba8,
        (0..8)
            .flat_map(|i| {
                let [r, g, b] = if i % 4 < 2 {
                    altered.map(linear_to_srgb_u8)
                } else {
                    [180; 3]
                };
                [r, g, b, 255]
            })
            .collect(),
    )
    .unwrap();
    let report = check_spatial_correspondence(
        &source,
        &candidate,
        &masks,
        &plan,
        &CorrespondenceThresholds::default(),
    )
    .unwrap();
    assert!(report.novel_chromatic_edges > 0);
    assert!(!report.passed());
}

#[test]
fn shifted_ink_and_wrong_region_colors_fail() {
    let (source, mut masks, mut plan) = fixture(&[0, 255, 255, 255, 255, 255, 255, 255]);
    masks.r = vec![1, 1, 1, 1, 2, 2, 2, 2];
    plan.regions
        .insert(1, RegionColor::from_srgb([210, 40, 40]));
    plan.regions
        .insert(2, RegionColor::from_srgb([40, 40, 210]));
    let layer = build_region_flat_field(&masks, &plan).unwrap();
    let good = compose_page(
        &source,
        &masks,
        &layer,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    let t = CorrespondenceThresholds::default();
    assert!(
        check_spatial_correspondence(&source, &good, &masks, &plan, &t)
            .unwrap()
            .passed()
    );
    for kind in 0..3 {
        let mut bytes = good.bytes().to_vec();
        match kind {
            0 => bytes[..8].rotate_left(4),
            1 => {
                for p in bytes.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
            }
            _ => bytes[8..12].copy_from_slice(good.pixel_bytes(5)),
        }
        let candidate = CanonicalImage::new(8, 1, BitDepth::Rgba8, bytes).unwrap();
        let report = check_spatial_correspondence(&source, &candidate, &masks, &plan, &t).unwrap();
        assert!(!report.passed());
        if kind == 0 {
            assert!(report.ink_detail_losses > 0);
        } else {
            assert!(report.region_color_outliers > 0);
        }
    }
}

#[test]
fn shifted_host_ink_cannot_darken_an_editable_strip_next_to_protection() {
    for reverse in [false, true] {
        for (p, u) in [(1, 0), (0, 1), (0, 0)] {
            for thickness in 1..=3 {
                let mut source_gray = [200; 12];
                source_gray[0] = 0;
                let mut host_gray = [240; 12];
                host_gray[..=thickness].fill(12);
                if reverse {
                    source_gray.reverse();
                    host_gray.reverse();
                }
                let (source, mut masks, plan) = fixture(&source_gray);
                let (candidate, _, _) = fixture(&host_gray);
                let edge = if reverse { 11 } else { 0 };
                masks.a[edge] = 0;
                masks.e[edge] = 0;
                masks.p[edge] = p;
                masks.u[edge] = u;
                masks.r[edge] = 0;
                let actual = compose_smooth(&source, &candidate, &masks, &plan);
                let expected = compose_page(
                    &source,
                    &masks,
                    &build_region_flat_field(&masks, &plan).unwrap(),
                    &ComposeOptions::default(),
                    &CpuComputeKernel,
                )
                .unwrap();
                assert_eq!(actual.bytes(), expected.image.bytes());
            }
        }
    }
}

#[test]
fn supported_host_color_reaches_the_boundary_only_through_its_own_material() {
    let (source, mut masks, mut plan) = fixture(&[0, 200, 200, 200, 200, 200, 200, 200]);
    let (host, _, _) = fixture(&[0, 164, 165, 166, 167, 168, 169, 170]);
    masks.p[0] = 1;
    masks.e[0] = 0;
    masks.a[0] = 0;
    masks.r[0] = 0;
    let supported = compose_smooth(&source, &host, &masks, &plan);
    assert!(supported.pixel_bytes(1)[0].abs_diff(164) <= 1);
    masks.r[4..].fill(2);
    plan.regions
        .insert(2, RegionColor::from_srgb([120, 240, 150]));
    let split = compose_smooth(&source, &host, &masks, &plan);
    assert_ne!(split.pixel_bytes(1), supported.pixel_bytes(1));
    assert_eq!(split.pixel_bytes(7), supported.pixel_bytes(7));
}

#[test]
fn a_narrow_vertical_strip_keeps_smooth_color_close_to_its_swatch() {
    for width in 1..=6 {
        let h = width + 2;
        let mut tones = vec![200; h];
        tones[0] = 0;
        tones[h - 1] = 0;
        let (_, mut masks, mut plan) = fixture(&tones);
        let column = |v: &[u8]| {
            CanonicalImage::new(
                1,
                h as u32,
                BitDepth::Rgba8,
                v.iter().flat_map(|&x| [x, x, x, 255]).collect(),
            )
            .unwrap()
        };
        let source = column(&tones);
        masks.width = 1;
        masks.height = h as u32;
        for i in [0, h - 1] {
            masks.p[i] = 1;
            masks.e[i] = 0;
            masks.a[i] = 0;
            masks.r[i] = 0;
        }
        plan.regions.insert(1, RegionColor::from_srgb([208; 3]));
        for (i, pixel) in tones.iter_mut().enumerate().take(h - 1).skip(1) {
            *pixel = 165 + i as u8;
        }
        let output = compose_smooth(&source, &column(&tones), &masks, &plan);
        for (i, &tone) in tones.iter().enumerate() {
            assert!(
                output.pixel_bytes(i)[0].abs_diff(tone) <= 1,
                "width {width}, row {i}"
            );
        }
    }
}

#[test]
fn a_moderately_darker_host_sample_cannot_consume_a_one_pixel_highlight() {
    let (source, mut masks, mut plan) = fixture(&[0, 200, 0]);
    let (candidate, _, _) = fixture(&[0, 150, 0]);
    plan.regions.insert(1, RegionColor::from_srgb([208; 3]));
    for i in [0, 2] {
        masks.p[i] = 1;
        masks.e[i] = 0;
        masks.a[i] = 0;
        masks.r[i] = 0;
    }
    let output = compose_smooth(&source, &candidate, &masks, &plan);
    let expected = build_region_flat_field(&masks, &plan).unwrap();
    let baseline = compose_page(
        &source,
        &masks,
        &expected,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap();
    assert_eq!(output.bytes(), baseline.image.bytes());
}

#[test]
fn invisible_source_rgb_cannot_change_visible_smooth_shading() {
    let (_, masks, mut plan) = fixture(&[255; 3]);
    plan.regions.insert(1, RegionColor::from_srgb([220; 3]));
    for depth in [BitDepth::Rgba8, BitDepth::Rgba16] {
        let max = match depth {
            BitDepth::Rgba8 => u16::from(u8::MAX),
            BitDepth::Rgba16 => u16::MAX,
        };
        let image = |mut samples: [(u8, u16); 3], hidden_index| {
            samples.swap(2, hidden_index);
            let bytes = match depth {
                BitDepth::Rgba8 => samples
                    .into_iter()
                    .flat_map(|(g, a)| [g, g, g, a as u8])
                    .collect(),
                BitDepth::Rgba16 => samples
                    .into_iter()
                    .flat_map(|(g, a)| {
                        let g = u16::from(g) * 257;
                        [g, g, g, a].into_iter().flat_map(u16::to_le_bytes)
                    })
                    .collect(),
            };
            CanonicalImage::new(3, 1, depth, bytes).unwrap()
        };
        for hidden_index in [1, 2] {
            let render = |gray, opacity, coverage: &MaskBuffers| {
                let source = image([(200, max), (200, max), (gray, opacity)], hidden_index);
                // This third raw ratio already exceeds 1.01 on main, independent
                // of the proposed transparent-ratio rejection in the raw stage.
                let proposal = image([(140, max), (140, max), (255, opacity)], hidden_index);
                let layer = extract_smooth_field(
                    &source,
                    &proposal,
                    coverage,
                    &plan,
                    &SmoothFieldConfig::default(),
                )
                .unwrap();
                let output = compose_page(
                    &source,
                    coverage,
                    &layer,
                    &ComposeOptions::default(),
                    &CpuComputeKernel,
                )
                .unwrap()
                .image;
                let stride = depth.bytes_per_pixel();
                let alpha_start = stride * 3 / 4;
                for i in 0..3 {
                    assert_eq!(
                        &output.pixel_bytes(i)[alpha_start..],
                        &source.pixel_bytes(i)[alpha_start..]
                    );
                }
                output
            };
            let baseline = render(200, 0, &masks);
            let changed = render(150, 0, &masks);
            let mut disconnected = masks.clone();
            disconnected.a[hidden_index] = 0;
            let masked = render(150, 0, &disconnected);
            // A native alpha sample of one is still evidence, even in RGBA16.
            let partial = render(150, 1, &masks);
            let opaque = render(150, max, &masks);
            for i in (0..3).filter(|&i| i != hidden_index) {
                assert_eq!(baseline.pixel_bytes(i), changed.pixel_bytes(i));
                assert_eq!(changed.pixel_bytes(i), masked.pixel_bytes(i));
                assert_eq!(partial.pixel_bytes(i), opaque.pixel_bytes(i));
                assert_ne!(partial.pixel_bytes(i), changed.pixel_bytes(i));
            }
        }
    }
}
