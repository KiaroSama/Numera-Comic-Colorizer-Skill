use crate::local_tone::{FEATHER_PIXELS, ToneRange, baseline_luminance, visit_local_regions_where};
use crate::*;
use std::collections::BTreeMap;

/// Per-pixel transient storage while smooth-field ratios and edge distances coexist.
pub const SMOOTH_FIELD_WORKING_BYTES_PER_PIXEL: usize = size_of::<Option<[f32; 3]>>() + 1;

pub const COMPOSE_ALGORITHM_VERSION: &str = "compose-v2";
pub fn build_region_flat_field(
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
) -> CoreResult<ColorLayer> {
    let n = masks.validate()?;
    let colors = material_factors(plan)?;
    Ok(region_flat_field(masks, n, &colors))
}

pub(crate) fn material_factors(plan: &RegionColorPlan) -> CoreResult<BTreeMap<u16, [f32; 3]>> {
    plan.regions
        .iter()
        .map(|(&id, color)| Ok((id, color.factor()?)))
        .collect()
}

fn region_flat_field(
    masks: &MaskBuffers,
    n: usize,
    colors: &BTreeMap<u16, [f32; 3]>,
) -> ColorLayer {
    let mut alpha = masks.a.clone();
    let mut field_linear_rgb = vec![[0.0; 3]; n];
    for (i, a) in alpha.iter_mut().enumerate() {
        if *a != 0 {
            if let Some(&c) = colors.get(&masks.r[i]) {
                field_linear_rgb[i] = c;
            } else {
                *a = 0;
            }
        }
    }
    ColorLayer {
        width: masks.width,
        height: masks.height,
        mode: ColorMode::RegionFlat,
        algorithm_version: COMPOSE_ALGORITHM_VERSION.into(),
        field_linear_rgb,
        alpha,
        region_ids: masks.r.clone(),
    }
}
#[derive(Clone, Copy, Debug)]
pub struct SmoothFieldConfig {
    pub epsilon: f32,
    pub max_ratio_jump: f32,
    pub source_edge_threshold: f32,
}
impl Default for SmoothFieldConfig {
    fn default() -> Self {
        Self {
            epsilon: 0.015,
            max_ratio_jump: 0.20,
            source_edge_threshold: 0.04,
        }
    }
}
pub fn extract_smooth_field(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    config: &SmoothFieldConfig,
) -> CoreResult<ColorLayer> {
    let dims = (masks.width, masks.height);
    if source.dimensions() != dims || candidate.dimensions() != dims {
        return Err(CoreError::Invalid("smooth field dimensions"));
    }
    if config.epsilon == 0.0
        || [
            config.epsilon,
            config.max_ratio_jump,
            config.source_edge_threshold,
        ]
        .into_iter()
        .any(|x| !(0.0..=1.0).contains(&x))
    {
        return Err(CoreError::Invalid("smooth field thresholds"));
    }
    let n = masks.validate()?;
    let colors = material_factors(plan)?;
    let mut layer = region_flat_field(masks, n, &colors);
    layer.mode = ColorMode::SmoothField;
    let mut raw: Vec<_> = layer
        .alpha
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            if a == 0 {
                return None;
            }
            let s = source.linear_rgb(i);
            let g = candidate.linear_rgb(i);
            let ratio: [f32; 3] = std::array::from_fn(|c| g[c] / s[c].max(config.epsilon));
            (s.into_iter().all(|v| v > config.epsilon) && ratio.into_iter().all(|v| v <= 1.01))
                .then(|| ratio.map(|v| v.min(1.0)))
        })
        .collect();
    reject_unsupported_edge_ratios(masks, &layer.field_linear_rgb, &mut raw, config);
    for (i, field) in layer.field_linear_rgb.iter_mut().enumerate() {
        let Some(center) = raw[i] else {
            continue;
        };
        let lum = relative_luminance(source.linear_rgb(i));
        let mut sum = center.map(|v| 2.0 * v);
        let mut weight = 2.0;
        let mut invalid = false;
        for j in neighbors(i, masks.width as usize, raw.len())
            .into_iter()
            .flatten()
        {
            if masks.r[i] != masks.r[j] {
                continue;
            }
            let Some(other) = raw[j] else {
                continue;
            };
            if center
                .into_iter()
                .zip(other)
                .any(|(a, b)| (a - b).abs() > config.max_ratio_jump)
            {
                invalid |= (lum - relative_luminance(source.linear_rgb(j))).abs()
                    <= config.source_edge_threshold;
                continue;
            }
            for c in 0..3 {
                sum[c] += other[c];
            }
            weight += 1.0;
        }
        if !invalid {
            *field = sum.map(|x| x / weight);
        }
    }
    drop(raw);
    retain_source_shading(source, masks, &mut layer, config.epsilon);
    restore_local_shading(source, masks, &mut layer, &colors);
    Ok(layer)
}

// A resampled host outline can extend a few pixels beyond the source ink.
// There the dark ratio is valid in isolation, but the adjacent brighter fill
// may have no usable ratio at all. Require support from the material interior.
fn reject_unsupported_edge_ratios(
    masks: &MaskBuffers,
    approved: &[[f32; 3]],
    raw: &mut [Option<[f32; 3]>],
    config: &SmoothFieldConfig,
) {
    const BAND: u8 = 3;
    let w = masks.width as usize;
    let n = raw.len();
    if !(0..n).any(|i| masks.protected(i)) {
        return;
    }

    // Two sweeps give the capped four-connected distance to protection.
    let mut depth = vec![BAND + 1; n];
    for i in 0..n {
        if masks.protected(i) {
            depth[i] = 0;
            continue;
        }
        if i >= w {
            depth[i] = depth[i].min(depth[i - w] + 1);
        }
        if !i.is_multiple_of(w) {
            depth[i] = depth[i].min(depth[i - 1] + 1);
        }
    }
    for i in (0..n).rev() {
        if i + w < n {
            depth[i] = depth[i].min(depth[i + w] + 1);
        }
        if i % w + 1 < w {
            depth[i] = depth[i].min(depth[i + 1] + 1);
        }
    }

    // Work outwards. A strip of misplaced ink cannot validate itself.
    // Clearing a ratio preserves the approved flat field already in the layer.
    for d in (1..=BAND).rev() {
        for i in 0..n {
            if depth[i] != d {
                continue;
            }
            let Some(center) = raw[i] else { continue };
            let consistent = |other: [f32; 3]| {
                center
                    .into_iter()
                    .zip(other)
                    .all(|(a, b)| (a - b).abs() <= config.max_ratio_jump)
            };
            let mut inward = neighbors(i, w, n)
                .into_iter()
                .flatten()
                .filter(|&j| depth[j] > d && masks.r[i] == masks.r[j])
                .peekable();
            // Very thin materials have no deep interior. At their local
            // distance maximum use the approved swatch as the reference.
            // Bound relative darkening too, since a small absolute ratio
            // change can still erase most of a fine highlight against ink.
            let supported = if inward.peek().is_none() {
                consistent(approved[i])
                    && relative_luminance(center)
                        >= relative_luminance(approved[i]) * (1.0 - config.source_edge_threshold)
            } else {
                inward.any(|j| raw[j].is_some_and(consistent))
            };
            if !supported {
                raw[i] = None;
            }
        }
    }
}

// Native alpha, not rounded display opacity, determines whether source RGB
// contributes visual evidence. Manual coverage can include transparent pixels.
fn source_visible(source: &CanonicalImage, i: usize) -> bool {
    let pixel = source.pixel_bytes(i);
    match source.bit_depth() {
        BitDepth::Rgba8 => pixel[3] != 0,
        BitDepth::Rgba16 => pixel[6] != 0 || pixel[7] != 0,
    }
}

fn restore_local_shading(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &mut ColorLayer,
    colors: &BTreeMap<u16, [f32; 3]>,
) {
    let (width, height) = (masks.width as usize, masks.height as usize);
    let mut weights = Vec::new();
    visit_local_regions_where(
        masks,
        |i| source_visible(source, i),
        |window, pixels| {
            let Some(&factor) = colors.get(&masks.r[pixels[0]]) else {
                return;
            };
            let mut range = ToneRange::default();
            for &i in pixels {
                let rgb = source.linear_rgb(i);
                let y = relative_luminance(rgb);
                let a = layer.alpha[i];
                range.add([
                    y,
                    baseline_luminance(rgb, y, factor, a),
                    baseline_luminance(rgb, y, layer.field_linear_rgb[i], a),
                ]);
            }
            // Restore more contrast than QA requires, leaving room for output quantization.
            if range.lost(0.5) {
                if weights.is_empty() {
                    weights.resize(layer.alpha.len(), 0u8);
                }
                for &i in pixels {
                    weights[i] = weights[i].max(window.blend_weight(i, width, height));
                }
            }
        },
    );
    for (i, weight) in weights.into_iter().enumerate().filter(|&(_, w)| w != 0) {
        let factor = colors[&masks.r[i]];
        let t = f32::from(weight) / FEATHER_PIXELS as f32;
        let field = &mut layer.field_linear_rgb[i];
        *field = std::array::from_fn(|c| field[c] + t * (factor[c] - field[c]));
    }
}

#[derive(Default)]
struct LogFit {
    count: f64,
    source_mean: f64,
    factor_mean: f64,
    variance: f64,
    covariance: f64,
}
impl LogFit {
    fn add(&mut self, source: f64, factor: f64) {
        self.count += 1.0;
        let dx = source - self.source_mean;
        self.source_mean += dx / self.count;
        self.factor_mean += (factor - self.factor_mean) / self.count;
        self.variance += dx * (source - self.source_mean);
        self.covariance += dx * (factor - self.factor_mean);
    }
}

fn retain_source_shading(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &mut ColorLayer,
    epsilon: f32,
) {
    let log_source = |i| f64::from(relative_luminance(source.linear_rgb(i)).max(epsilon)).ln();
    let mut fits = BTreeMap::<u16, LogFit>::new();
    for (i, &field) in layer.field_linear_rgb.iter().enumerate() {
        if layer.alpha[i] != 0 && source_visible(source, i) && relative_luminance(field) > epsilon {
            fits.entry(masks.r[i])
                .or_default()
                .add(log_source(i), f64::from(relative_luminance(field)).ln());
        }
    }
    let corrections: BTreeMap<_, _> = fits
        .into_iter()
        .filter_map(|(id, fit)| {
            // A slope of -1 cancels source shading. Limit inverse luminance modulation.
            let slope = fit.covariance / fit.variance;
            (fit.variance > 1e-6 && slope < -0.3).then_some((id, (fit.source_mean, -0.3 - slope)))
        })
        .collect();
    for (i, field) in layer.field_linear_rgb.iter_mut().enumerate() {
        if layer.alpha[i] != 0
            && source_visible(source, i)
            && let Some(&(mean, slope)) = corrections.get(&masks.r[i])
        {
            let scale = ((log_source(i) - mean) * slope).exp() as f32;
            let peak = field.iter().copied().fold(0.0, f32::max);
            if peak > 0.0 {
                *field = field.map(|value| value * scale.min(1.0 / peak));
            }
        }
    }
}

pub(crate) fn neighbors(i: usize, w: usize, n: usize) -> [Option<usize>; 4] {
    [
        (!i.is_multiple_of(w)).then(|| i - 1),
        (i % w + 1 < w).then_some(i + 1),
        i.checked_sub(w),
        (i + w < n).then_some(i + w),
    ]
}
