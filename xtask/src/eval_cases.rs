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
        return Err(evidence.into());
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
        32 => check(
            reserve_attempt(3, 3, None).is_err()
                && reserve_attempt(1, 3, Some(colorizer_ir::JobState::OutcomeUnknown)).is_err(),
            "Image attempt cap and unresolved attempt block a new submission.",
        ),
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
    let source = CanonicalImage::new(10, 6, BitDepth::Rgba8, vec![210; 240])?;
    let transform = DeclaredTransform::UniformScalePad {
        src_w: 4,
        src_h: 2,
        dst_w: 10,
        dst_h: 6,
        scale_x: 2.0,
        scale_y: 2.0,
        pad_left: 1,
        pad_top: 1,
    };
    check(
        validate_and_register_candidate((4, 2), &source, DeclaredTransform::Identity).is_err()
            && validate_and_register_candidate((4, 2), &source, transform).is_ok(),
        "Undeclared output dimensions fail and a uniform bounded scale and padding register.",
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
        let candidate = raster(4, 2, [[230, 230, 230, 255]; 8])?;
        let report = check_spatial_correspondence(
            &source,
            &candidate,
            &masks,
            &colors,
            &CorrespondenceThresholds::default(),
        )?;
        return check(
            !report.passed(),
            "Removing a source ink structure fails spatial correspondence.",
        );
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
