use crate::{Result, read_json};
use colorcore_rs::*;
use colorizer_host::{RouteSelection, select_capability_route};
use colorizer_ir::{
    CapabilitySupport, PageClassification, PageId, RenderAttempt, SceneContext,
    SceneLightingOverride, build_search_briefs, reserve_attempt,
};
use std::{collections::BTreeMap, path::Path};

pub(super) fn check(condition: bool, evidence: &'static str) -> Result<String> {
    if !condition {
        return Err(format!("Failed expectation: {evidence}").into());
    }
    Ok(evidence.into())
}

pub(super) fn run(case: u32, root: &Path) -> Option<Result<String>> {
    Some(match case {
        2 => spot(),
        7 => lighting(),
        9 => search_cap(),
        17 | 18 => contours(case),
        19..=21 => host_route(case, root),
        23 => transforms(),
        32 => repairs(),
        39 => smooth(),
        _ => return None,
    })
}

fn spot() -> Result<String> {
    let mut page = image::RgbImage::from_pixel(20, 20, image::Rgb([180; 3]));
    page.put_pixel(7, 8, image::Rgb([200, 15, 70]));
    let (class, evidence) = colorizer_vision::classify_page_image(&page.into());
    check(
        class == PageClassification::SpotColor
            && evidence.colored_pixels == 1
            && evidence.colored_mask.get_pixel(7, 8).0 != [0]
            && evidence.colored_mask.get_pixel(8, 8).0 == [0],
        "Spot-color pixel is identified separately from the surrounding art.",
    )
}

fn lighting() -> Result<String> {
    let night = PageId::new("night")?;
    let day = PageId::new("day")?;
    let context = SceneContext {
        revision: 1,
        overrides: vec![SceneLightingOverride {
            scene_id: "night".into(),
            page_ids: vec![night.clone()],
            temperature_bias: -0.5,
            saturation_multiplier: 0.7,
            tint_srgb: None,
        }],
    };
    check(
        context
            .lighting_for(&night)?
            .is_some_and(|r| r.temperature_bias < 0.0)
            && context.lighting_for(&day)?.is_none(),
        "Night lighting is scoped to its page and leaves the day page unchanged.",
    )
}

fn search_cap() -> Result<String> {
    let key = ("character".to_owned(), "state".to_owned());
    check(
        build_search_briefs(
            &[key.clone(), key.clone()],
            &BTreeMap::from([(key.clone(), 2)]),
        )
        .len()
            == 1
            && build_search_briefs(
                std::slice::from_ref(&key),
                &BTreeMap::from([(key.clone(), 3)]),
            )
            .is_empty(),
        "Duplicate requests coalesce and no fourth search brief is emitted.",
    )
}

fn repairs() -> Result<String> {
    use colorizer_ir::{
        DEFAULT_MAX_REPAIR_ROUNDS, DefectCode, DefectFinding, FindingSeverity, QaReport, RegionId,
        RepairDisposition, WorkRoot, load_project, plan_repairs,
    };
    let temp = tempfile::tempdir()?;
    colorizer_host::generate_exchange_examples(temp.path())?;
    let project = load_project(&WorkRoot::open(temp.path())?)?;
    let page = &project.pages[0];
    let first = Some(RegionId::new("coat")?);
    let second = Some(RegionId::new("hat")?);
    let report = QaReport {
        page_id: page.page_id.clone(),
        policy_version: "fixture".into(),
        passed: false,
        hard_gate_failures: [first.clone(), second.clone()]
            .map(|region_id| DefectFinding {
                code: DefectCode::InkDetailLost,
                severity: FindingSeverity::HardFail,
                page_id: page.page_id.clone(),
                region_id,
                message: "fixture ink loss".into(),
                measured_value: None,
                threshold: None,
            })
            .into(),
        measured_findings: vec![],
        protected_changed_pixels: 0,
        editable_coverage_ratio: 1.0,
        source_sha256: page.canonical_sha256.clone(),
        rendered_sha256: page.canonical_sha256.clone(),
    };
    for round in [
        DEFAULT_MAX_REPAIR_ROUNDS - 1,
        DEFAULT_MAX_REPAIR_ROUNDS,
        DEFAULT_MAX_REPAIR_ROUNDS + 1,
    ] {
        let counts = BTreeMap::from([(first.clone(), round)]);
        let plan = plan_repairs(&project, &report, &counts)?;
        let capped = round >= DEFAULT_MAX_REPAIR_ROUNDS;
        check(
            plan.blocked == capped
                && plan.items.len() == 2
                && plan.items.iter().any(|item| {
                    item.region_id == first
                        && item.round == DEFAULT_MAX_REPAIR_ROUNDS
                        && item.disposition
                            == if capped {
                                RepairDisposition::Blocked
                            } else {
                                RepairDisposition::Ready
                            }
                })
                && plan.items.iter().any(|item| {
                    item.region_id == second
                        && item.round == 1
                        && item.disposition == RepairDisposition::Ready
                })
                && plan == plan_repairs(&project, &report, &counts)?,
            "Repair rounds cap only the repeatedly failed region and planning does not consume a round.",
        )?;
    }
    check(
        reserve_attempt(3, 3, None).is_err()
            && reserve_attempt(1, 3, Some(colorizer_ir::JobState::OutcomeUnknown)).is_err(),
        "Image attempt cap, unresolved attempt and independent failed-region repair cap block further work.",
    )
}

fn host_route(case: u32, root: &Path) -> Result<String> {
    let attempt: RenderAttempt = read_json(&root.join("examples/host-exchange/attempt.json"))?;
    let mut caps = attempt.capabilities;
    caps.source_edit = CapabilitySupport::Supported;
    caps.native_mask = CapabilitySupport::Unsupported;
    caps.original_retrieval = CapabilitySupport::Supported;
    caps.max_references = Some(1);
    let route = |caps: &colorizer_ir::HostCapabilities, n| {
        select_capability_route(caps, colorizer_ir::ColorMode::SmoothField, n)
    };
    match case {
        19 => check(
            route(&caps, 1)? == RouteSelection::SourceConditionedLocalMask,
            "Missing native-mask support selects the local mask route.",
        ),
        20 => {
            let full = route(&caps, 2)?;
            caps.source_edit = CapabilitySupport::Unsupported;
            check(
                full == RouteSelection::AwaitingHostRender
                    && route(&caps, 1)? == RouteSelection::PaletteOnlyFallback,
                "Reference overflow waits; unsupported source editing selects palette-only output.",
            )
        }
        _ => {
            caps.model_identity = None;
            caps.seed_control = CapabilitySupport::Unknown;
            check(
                route(&caps, 1)? == RouteSelection::SourceConditionedLocalMask,
                "Unknown model identity and seed support do not prevent the local mask route.",
            )
        }
    }
}

fn transforms() -> Result<String> {
    let samples = [
        [12, 30, 44, 255],
        [61, 74, 80, 255],
        [92, 101, 120, 255],
        [132, 140, 159, 255],
    ];
    let padding = [250, 1, 244, 255];
    let source = raster(
        12,
        7,
        (0..84).map(|i| {
            let (x, y) = (i % 12, i / 12);
            if (1..9).contains(&x) && (2..6).contains(&y) {
                samples[usize::from(x >= 5) + 2 * usize::from(y >= 4)]
            } else {
                padding
            }
        }),
    )?;
    let before = source.clone();
    let transform = DeclaredTransform::UniformScalePad {
        src_w: 4,
        src_h: 2,
        dst_w: 12,
        dst_h: 7,
        scale_x: 2.0,
        scale_y: 2.0,
        pad_left: 1,
        pad_top: 2,
    };
    let expected = raster(
        4,
        2,
        [
            samples[0], samples[0], samples[1], samples[1], samples[2], samples[2], samples[3],
            samples[3],
        ],
    )?;
    let registered = validate_and_register_candidate((4, 2), &source, transform)?;
    let shifted = DeclaredTransform::UniformScalePad {
        src_w: 4,
        src_h: 2,
        dst_w: 12,
        dst_h: 7,
        scale_x: 2.0,
        scale_y: 2.0,
        pad_left: 3,
        pad_top: 2,
    };
    check(
        validate_and_register_candidate((4, 2), &source, DeclaredTransform::Identity).is_err()
            && registered.dimensions() == (4, 2)
            && (0..8).all(|i| registered.pixel_bytes(i) == expected.pixel_bytes(i))
            && validate_and_register_candidate((4, 2), &source, shifted)
                .is_ok_and(|bad| (0..8).any(|i| bad.pixel_bytes(i) != expected.pixel_bytes(i)))
            && validate_and_register_candidate((4, 2), &expected, DeclaredTransform::Identity)
                .is_ok_and(|same| (0..8).all(|i| same.pixel_bytes(i) == expected.pixel_bytes(i)))
            && (0..84).all(|i| source.pixel_bytes(i) == before.pixel_bytes(i)),
        "Identity and asymmetric padding preserve expected quadrant coordinates; shifted or undeclared geometry is rejected by the fixture.",
    )
}

fn raster(w: u32, h: u32, samples: impl IntoIterator<Item = [u8; 4]>) -> Result<CanonicalImage> {
    Ok(CanonicalImage::new(
        w,
        h,
        BitDepth::Rgba8,
        samples.into_iter().flatten().collect(),
    )?)
}

fn fixture(w: u32, h: u32) -> (MaskBuffers, RegionColorPlan) {
    let n = (w * h) as usize;
    let masks = MaskBuffers {
        width: w,
        height: h,
        p: vec![0; n],
        e: vec![1; n],
        u: vec![0; n],
        a: vec![255; n],
        r: vec![1; n],
    };
    let mut colors = RegionColorPlan::default();
    colors
        .regions
        .insert(1, RegionColor::from_srgb([180, 100, 70]));
    (masks, colors)
}

fn contours(case: u32) -> Result<String> {
    let (masks, colors) = fixture(4, 2);
    if case == 17 {
        let source = raster(
            4,
            2,
            (0..8).map(|i| {
                let c = if i % 4 == 0 { 0 } else { 230 };
                [c, c, c, 255]
            }),
        )?;
        return ink_control(&source, &masks, &colors);
    }
    let source = raster(4, 2, [[180, 180, 180, 255]; 8])?;
    let y = source.linear_rgb(0)[0];
    let [r, g, b] = [y + 0.30, y - 0.30 * 0.2126 / 0.7152, y].map(linear_to_srgb_u8);
    let candidate = raster(
        4,
        2,
        (0..8).map(|i| {
            if i % 4 < 2 {
                [r, g, b, 255]
            } else {
                [180, 180, 180, 255]
            }
        }),
    )?;
    let report = check_spatial_correspondence(
        &source,
        &candidate,
        &masks,
        &colors,
        &CorrespondenceThresholds::default(),
    )?;
    check(
        report.novel_chromatic_edges > 0 && !report.passed(),
        "Same-luminance chromatic contour fails correspondence.",
    )
}

fn ink_control(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    colors: &RegionColorPlan,
) -> Result<String> {
    let field = build_region_flat_field(masks, colors)?;
    let good = compose_page(
        source,
        masks,
        &field,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )?
    .image;
    let thresholds = CorrespondenceThresholds::default();
    let measure =
        |candidate| check_spatial_correspondence(source, candidate, masks, colors, &thresholds);
    let mut erased = good.bytes().to_vec();
    for offset in [0, 16] {
        erased[offset..offset + 4].copy_from_slice(good.pixel_bytes(1));
    }
    let erased = CanonicalImage::new(4, 2, BitDepth::Rgba8, erased)?;
    let mut wrong_color = good.bytes().to_vec();
    for p in wrong_color.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let wrong_color = CanonicalImage::new(4, 2, BitDepth::Rgba8, wrong_color)?;
    let erasure = measure(&erased)?;
    let chroma = measure(&wrong_color)?;
    check(
        measure(&good)?.passed()
            && erasure.ink_detail_losses > 0
            && erasure.structure_edge_mismatches > 0
            && erasure.region_color_outliers == 0
            && chroma.region_color_outliers > 0
            && chroma.ink_detail_losses == 0,
        "The intact fine line passes, erased ink fails with structural loss and no color outliers, and wrong color alone has no ink loss.",
    )
}

fn smooth() -> Result<String> {
    let (masks, colors) = fixture(9, 1);
    let source = raster(
        9,
        1,
        (0..9).map(|i| {
            let c = if i % 2 == 0 { 160 } else { 220 };
            [c, c, c, 255]
        }),
    )?;
    let expected = |i| [0.42 + i as f32 * 0.04, 0.26, 0.16];
    let proposed = raster(
        9,
        1,
        (0..9).map(|i| {
            let [r, g, b] = expected(i).map(|v| linear_to_srgb_u8(v * source.linear_rgb(i)[0]));
            [r, g, b, 255]
        }),
    )?;
    let field = extract_smooth_field(
        &source,
        &proposed,
        &masks,
        &colors,
        &SmoothFieldConfig::default(),
    )?;
    let out = compose_page(
        &source,
        &masks,
        &field,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )?
    .image;
    check(
        (1..8).all(|i| {
            let s = source.linear_rgb(i)[0];
            let value = out.linear_rgb(i)[0];
            (value - s * expected(i)[0]).abs() < 0.012
                && (value - s * s * expected(i)[0]).abs() > 0.04
        }) && field.field_linear_rgb[7][0] - field.field_linear_rgb[1][0] > 0.19,
        "Smooth field retains local color variation with one source-tone factor.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg_accept_padding() {
        transforms().unwrap();
    }

    #[test]
    fn reg_accept_repairs() {
        repairs().unwrap();
    }

    #[test]
    fn reg_accept_ink() {
        contours(17).unwrap();
        contours(18).unwrap();
    }

    #[test]
    fn reg_failure_detail() {
        let expectation = "Preserve the fine ink line.";
        assert_eq!(check(true, expectation).unwrap(), expectation);
        assert_eq!(
            check(false, expectation).unwrap_err().to_string(),
            "Failed expectation: Preserve the fine ink line."
        );
    }
}
