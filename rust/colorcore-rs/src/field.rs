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
    let mut last: Option<(u16, Option<[f32; 3]>)> = None;
    for (i, a) in alpha.iter_mut().enumerate() {
        if *a != 0 {
            let id = masks.r[i];
            let color = match last {
                Some((prev, c)) if prev == id => c,
                _ => {
                    let c = colors.get(&id).copied();
                    last = Some((id, c));
                    c
                }
            };
            if let Some(c) = color {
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
            // Invisible RGB is not evidence of a material color ratio.
            if a == 0 || source.alpha_is_zero(i) || candidate.alpha_is_zero(i) {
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
    let w = masks.width as usize;
    let h = masks.height as usize;
    let mut src_lum = vec![0.0f32; n];
    for (i, &item) in raw.iter().enumerate() {
        if item.is_some() {
            src_lum[i] = relative_luminance(source.linear_rgb(i));
        }
    }
    for row in 0..h {
        let base = row * w;
        for col in 0..w {
            let i = base + col;
            let Some(center) = raw[i] else {
                continue;
            };
            let lum = src_lum[i];
            let region = masks.r[i];
            let mut sum = center.map(|v| 2.0 * v);
            let mut weight = 2.0;
            let mut invalid = false;
            let mut visit = |j: usize| {
                if masks.r[j] != region {
                    return;
                }
                let Some(other) = raw[j] else {
                    return;
                };
                if (center[0] - other[0]).abs() > config.max_ratio_jump
                    || (center[1] - other[1]).abs() > config.max_ratio_jump
                    || (center[2] - other[2]).abs() > config.max_ratio_jump
                {
                    invalid |= (lum - src_lum[j]).abs() <= config.source_edge_threshold;
                    return;
                }
                for c in 0..3 {
                    sum[c] += other[c];
                }
                weight += 1.0;
            };
            if col > 0 {
                visit(i - 1);
            }
            if col + 1 < w {
                visit(i + 1);
            }
            if row > 0 {
                visit(i - w);
            }
            if row + 1 < h {
                visit(i + w);
            }
            if !invalid {
                layer.field_linear_rgb[i] = sum.map(|x| x / weight);
            }
        }
    }
    drop(raw);
    retain_source_shading(source, masks, &mut layer, config.epsilon, &src_lum);
    restore_local_shading(source, masks, &mut layer, &colors, &mut src_lum);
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
    let h = masks.height as usize;
    let n = raw.len();
    if !(0..n).any(|i| masks.protected(i)) {
        return;
    }

    // Two sweeps give the capped four-connected distance to protection.
    let mut depth = vec![BAND + 1; n];
    for row in 0..h {
        let base = row * w;
        for col in 0..w {
            let i = base + col;
            if masks.protected(i) {
                depth[i] = 0;
                continue;
            }
            let mut d = depth[i];
            if row > 0 {
                d = d.min(depth[i - w] + 1);
            }
            if col > 0 {
                d = d.min(depth[i - 1] + 1);
            }
            depth[i] = d;
        }
    }
    let mut buckets: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for row in (0..h).rev() {
        let base = row * w;
        for col in (0..w).rev() {
            let i = base + col;
            let mut d = depth[i];
            if row + 1 < h {
                d = d.min(depth[i + w] + 1);
            }
            if col + 1 < w {
                d = d.min(depth[i + 1] + 1);
            }
            depth[i] = d;
            if (1..=BAND).contains(&d) && raw[i].is_some() {
                buckets[(d - 1) as usize].push(i);
            }
        }
    }

    // Work outwards. A strip of misplaced ink cannot validate itself.
    // Clearing a ratio preserves the approved flat field already in the layer.
    for d in (1..=BAND).rev() {
        for &i in &buckets[(d - 1) as usize] {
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

fn restore_local_shading(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    layer: &mut ColorLayer,
    colors: &BTreeMap<u16, [f32; 3]>,
    src_lum: &mut [f32],
) {
    let n = layer.alpha.len();
    let (width, height) = (masks.width as usize, masks.height as usize);
    let mut base_lum = vec![0.0f32; n];
    let mut field_lum = vec![0.0f32; n];
    let mut last: Option<(u16, Option<[f32; 3]>)> = None;
    for i in 0..n {
        if layer.alpha[i] == 0 || source.alpha_is_zero(i) {
            continue;
        }
        let id = masks.r[i];
        let factor = match last {
            Some((prev, c)) if prev == id => c,
            _ => {
                let c = colors.get(&id).copied();
                last = Some((id, c));
                c
            }
        };
        if let Some(factor) = factor {
            let rgb = source.linear_rgb(i);
            let y = if src_lum[i] > 0.0 {
                src_lum[i]
            } else {
                let y = relative_luminance(rgb);
                src_lum[i] = y;
                y
            };
            let a = layer.alpha[i];
            base_lum[i] = baseline_luminance(rgb, y, factor, a);
            field_lum[i] = baseline_luminance(rgb, y, layer.field_linear_rgb[i], a);
        }
    }
    let mut weights = Vec::new();
    visit_local_regions_where(
        masks,
        |i| !source.alpha_is_zero(i),
        |window, pixels| {
            if !colors.contains_key(&masks.r[pixels[0]]) {
                return;
            }
            let mut range = ToneRange::default();
            for &i in pixels {
                range.add([src_lum[i], base_lum[i], field_lum[i]]);
            }
            // Restore more contrast than QA requires, leaving room for output quantization.
            if range.lost(0.5) {
                if weights.is_empty() {
                    weights.resize(n, 0u8);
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
    src_lum: &[f32],
) {
    let mut fits = BTreeMap::<u16, LogFit>::new();
    for (i, &field) in layer.field_linear_rgb.iter().enumerate() {
        if layer.alpha[i] != 0 && !source.alpha_is_zero(i) && relative_luminance(field) > epsilon {
            let sy = if src_lum[i] > 0.0 {
                src_lum[i]
            } else {
                relative_luminance(source.linear_rgb(i))
            };
            fits.entry(masks.r[i]).or_default().add(
                f64::from(sy.max(epsilon)).ln(),
                f64::from(relative_luminance(field)).ln(),
            );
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
    if corrections.is_empty() {
        return;
    }
    for (i, field) in layer.field_linear_rgb.iter_mut().enumerate() {
        if layer.alpha[i] != 0
            && !source.alpha_is_zero(i)
            && let Some(&(mean, slope)) = corrections.get(&masks.r[i])
        {
            let sy = if src_lum[i] > 0.0 {
                src_lum[i]
            } else {
                relative_luminance(source.linear_rgb(i))
            };
            let scale = ((f64::from(sy.max(epsilon)).ln() - mean) * slope).exp() as f32;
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
