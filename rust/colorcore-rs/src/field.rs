use crate::*;
use std::collections::BTreeMap;
pub fn build_region_flat_field(
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
) -> CoreResult<ColorLayer> {
    let n = masks.validate()?;
    let colors = plan
        .regions
        .iter()
        .map(|(&id, c)| Ok((id, c.factor()?)))
        .collect::<CoreResult<BTreeMap<_, _>>>()?;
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
    Ok(ColorLayer {
        width: masks.width,
        height: masks.height,
        mode: ColorMode::RegionFlat,
        algorithm_version: "1".into(),
        field_linear_rgb,
        alpha,
        region_ids: masks.r.clone(),
    })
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
    let mut layer = build_region_flat_field(masks, plan)?;
    layer.mode = ColorMode::SmoothField;
    let raw: Vec<_> = layer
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
    retain_source_shading(source, masks, &mut layer, config.epsilon);
    Ok(layer)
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
        if layer.alpha[i] != 0 && relative_luminance(field) > epsilon {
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
