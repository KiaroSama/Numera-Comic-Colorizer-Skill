use crate::*;
use std::collections::BTreeMap;

const MIN_TONAL_SPAN: f32 = 0.05;
const MIN_VISIBLE_RETENTION: f32 = 0.05;

struct ToneRange {
    low: [f32; 3],
    high: [f32; 3],
}
impl ToneRange {
    fn new(luminance: [f32; 3]) -> Self {
        Self {
            low: luminance,
            high: luminance,
        }
    }
    fn add(&mut self, luminance: [f32; 3]) {
        for (channel, value) in luminance.into_iter().enumerate() {
            self.low[channel] = self.low[channel].min(value);
            self.high[channel] = self.high[channel].max(value);
        }
    }
    fn lost(&self) -> bool {
        let [source, baseline, output] = std::array::from_fn(|i| self.high[i] - self.low[i]);
        source > MIN_TONAL_SPAN && output < visible_contrast(source, baseline)
    }
}

fn visible_contrast(source: f32, baseline: f32) -> f32 {
    (0.25 * baseline).max(MIN_VISIBLE_RETENTION * source)
}

fn baseline_luminance(rgb: [f32; 3], factor: [f32; 3], alpha: u8) -> f32 {
    let source = relative_luminance(rgb);
    if source <= ComposeOptions::default().preserve_black_ink_threshold {
        source
    } else {
        let target = relative_luminance(std::array::from_fn(|c| rgb[c] * factor[c]));
        source + (target - source) * (f32::from(alpha) / 255.0)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CorrespondenceThresholds {
    pub flat_luminance: f32,
    pub chromatic_edge: f32,
    pub region_delta_e: f32,
    pub ink_luminance: f32,
    pub structure_gradient: f32,
    pub maximum_energy_drift: f32,
}
impl Default for CorrespondenceThresholds {
    fn default() -> Self {
        Self {
            flat_luminance: 0.015,
            chromatic_edge: 0.055,
            region_delta_e: 0.13,
            ink_luminance: 0.015,
            structure_gradient: 0.11,
            maximum_energy_drift: 0.45,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct CorrespondenceMetrics {
    pub novel_chromatic_edges: u64,
    pub region_color_outliers: u64,
    pub protected_changed_pixels: u64,
    pub ink_detail_losses: u64,
    pub structure_edge_mismatches: u64,
    pub screentone_energy_drift: f32,
    pub screentone_drift_exceeded: bool,
}
impl CorrespondenceMetrics {
    pub fn passed(&self) -> bool {
        self.novel_chromatic_edges == 0
            && self.region_color_outliers == 0
            && self.protected_changed_pixels == 0
            && self.ink_detail_losses == 0
            && self.structure_edge_mismatches == 0
            && !self.screentone_drift_exceeded
    }
}
pub fn count_protected_pixel_diffs(
    source: &CanonicalImage,
    output: &CanonicalImage,
    masks: &MaskBuffers,
) -> CoreResult<u64> {
    let n = masks.validate()?;
    if source.dimensions() != (masks.width, masks.height)
        || output.dimensions() != source.dimensions()
        || source.bit_depth() != output.bit_depth()
    {
        return Err(CoreError::Invalid(
            "protected pixel comparison geometry or encoding",
        ));
    }
    Ok((0..n)
        .filter(|&i| masks.protected(i) && source.pixel_bytes(i) != output.pixel_bytes(i))
        .count() as u64)
}
pub fn check_spatial_correspondence(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    t: &CorrespondenceThresholds,
) -> CoreResult<CorrespondenceMetrics> {
    let n = masks.validate()?;
    if source.dimensions() != (masks.width, masks.height)
        || candidate.dimensions() != source.dimensions()
    {
        return Err(CoreError::Invalid("correspondence dimensions"));
    }
    if [
        t.flat_luminance,
        t.chromatic_edge,
        t.region_delta_e,
        t.ink_luminance,
        t.structure_gradient,
        t.maximum_energy_drift,
    ]
    .into_iter()
    .any(|v| !v.is_finite() || v < 0.0)
    {
        return Err(CoreError::Invalid("correspondence thresholds"));
    }
    let colors = plan
        .regions
        .iter()
        .map(|(&id, c)| Ok((id, c.factor()?)))
        .collect::<CoreResult<std::collections::BTreeMap<_, _>>>()?;
    let mut m = CorrespondenceMetrics::default();
    let mut tone_ranges = BTreeMap::<u16, ToneRange>::new();
    let mut lost_contrast = false;
    let mut original_energy = 0.0f64;
    let mut proposal_energy = 0.0f64;
    for i in 0..n {
        let s = source.linear_rgb(i);
        let g = candidate.linear_rgb(i);
        let y = relative_luminance(s);
        let yg = relative_luminance(g);
        if masks.protected(i) {
            let changed = if source.bit_depth() == candidate.bit_depth() {
                source.pixel_bytes(i) != candidate.pixel_bytes(i)
            } else {
                oklab_delta_e(linear_srgb_to_oklab(s), linear_srgb_to_oklab(g)) > 0.008
            };
            m.protected_changed_pixels += u64::from(changed);
            continue;
        }
        if masks.a[i] == 0 {
            continue;
        }
        if y <= t.ink_luminance && yg > y + t.ink_luminance {
            m.ink_detail_losses += 1;
        }
        let factor = colors.get(&masks.r[i]);
        if let Some(&factor) = factor
            && y > 0.10
        {
            let ratio = std::array::from_fn(|c| (g[c] / s[c].max(0.015)).min(1.0));
            if oklab_delta_e(linear_srgb_to_oklab(ratio), linear_srgb_to_oklab(factor))
                > t.region_delta_e
            {
                m.region_color_outliers += 1;
            }
        }
        let factor = factor.copied().unwrap_or([1.0; 3]);
        let expected = baseline_luminance(s, factor, masks.a[i]);
        tone_ranges
            .entry(masks.r[i])
            .and_modify(|range| range.add([y, expected, yg]))
            .or_insert_with(|| ToneRange::new([y, expected, yg]));
        let [_, a, b] = linear_srgb_to_oklab(g);
        for j in crate::field::neighbors(i, masks.width as usize, n)
            .into_iter()
            .flatten()
            .filter(|&j| j > i)
        {
            if masks.protected(j) || masks.r[i] != masks.r[j] || masks.a[j] == 0 {
                continue;
            }
            let sj = source.linear_rgb(j);
            let gj = candidate.linear_rgb(j);
            let ds = y - relative_luminance(sj);
            let dg = yg - relative_luminance(gj);
            let de = expected - baseline_luminance(sj, factor, masks.a[j]);
            let [_, aj, bj] = linear_srgb_to_oklab(gj);
            if ds.abs() <= t.flat_luminance && (a - aj).hypot(b - bj) > t.chromatic_edge {
                m.novel_chromatic_edges += 1;
            }
            let collapse =
                ds.abs() > t.flat_luminance && dg.abs() < visible_contrast(ds.abs(), de.abs());
            if (dg - de).abs() > t.structure_gradient || collapse {
                m.structure_edge_mismatches += 1;
            }
            if collapse {
                m.ink_detail_losses += 1;
                lost_contrast = true;
            }
            if ds.abs() > t.flat_luminance {
                original_energy +=
                    f64::from(de.abs().max(MIN_VISIBLE_RETENTION * ds.abs())).powi(2);
                proposal_energy += f64::from(dg).powi(2);
            }
        }
    }
    let collapsed_regions = tone_ranges.values().filter(|range| range.lost()).count() as u64;
    m.structure_edge_mismatches += collapsed_regions;
    m.ink_detail_losses += collapsed_regions;
    lost_contrast |= collapsed_regions != 0;
    if original_energy > 1e-6 {
        m.screentone_energy_drift =
            ((proposal_energy - original_energy).abs() / original_energy) as f32;
    }
    if lost_contrast {
        m.screentone_energy_drift = m.screentone_energy_drift.max(1.0);
    }
    m.screentone_drift_exceeded =
        lost_contrast || m.screentone_energy_drift > t.maximum_energy_drift;
    Ok(m)
}
