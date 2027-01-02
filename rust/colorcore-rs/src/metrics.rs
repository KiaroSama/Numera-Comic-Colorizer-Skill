use crate::field::material_factors;
use crate::local_tone::{
    MIN_VISIBLE_RETENTION, ToneRange, baseline_luminance, visible_contrast, visit_local_regions,
};
use crate::*;
use std::collections::BTreeMap;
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
/// Count changes to locked pixels, zero-coverage pixels, or source alpha.
pub fn count_protected_pixel_diffs(
    source: &CanonicalImage,
    output: &CanonicalImage,
    masks: &MaskBuffers,
) -> CoreResult<u64> {
    Ok(protected_pixel_diffs(source, output, masks)?.count() as u64)
}

/// Validate native geometry once and yield the indices of changed protected samples.
pub fn protected_pixel_diffs<'a>(
    source: &'a CanonicalImage,
    output: &'a CanonicalImage,
    masks: &'a MaskBuffers,
) -> CoreResult<impl Iterator<Item = usize> + 'a> {
    let n = masks.validate()?;
    if source.dimensions() != (masks.width, masks.height)
        || output.dimensions() != source.dimensions()
        || source.bit_depth() != output.bit_depth()
    {
        return Err(CoreError::Invalid(
            "protected pixel comparison geometry or encoding",
        ));
    }
    Ok((0..n).filter(move |&i| {
        ((masks.protected(i) || masks.a[i] == 0) && source.pixel_bytes(i) != output.pixel_bytes(i))
            || alpha_changed(source, output, i)
    }))
}

fn alpha_sample(img: &CanonicalImage, i: usize) -> u16 {
    let pixel = img.pixel_bytes(i);
    match img.bit_depth() {
        BitDepth::Rgba8 => u16::from(pixel[3]) * 257,
        BitDepth::Rgba16 => u16::from_le_bytes([pixel[6], pixel[7]]),
    }
}

fn alpha_changed(source: &CanonicalImage, output: &CanonicalImage, i: usize) -> bool {
    // Mixed-depth host proposals may round to the nearest 8-bit alpha sample.
    let tolerance = if source.bit_depth() == output.bit_depth() {
        0
    } else {
        128
    };
    alpha_sample(source, i).abs_diff(alpha_sample(output, i)) > tolerance
}
// The saved raster can only represent discrete sRGB samples. Predict that encoding
// from the source and approved palette before comparing adjacent-pixel energy.
fn encoded_baseline_rgb(
    rgb: [f32; 3],
    luminance: f32,
    factor: [f32; 3],
    alpha: u8,
    depth: BitDepth,
) -> [f32; 3] {
    let blend = if luminance <= ComposeOptions::default().preserve_black_ink_threshold {
        0.0
    } else {
        f32::from(alpha) / 255.0
    };
    let levels = match depth {
        BitDepth::Rgba8 => f32::from(u8::MAX),
        BitDepth::Rgba16 => f32::from(u16::MAX),
    };
    std::array::from_fn(|c| {
        let sample = rgb[c] * (1.0 - blend * (1.0 - factor[c]));
        let encoded = (linear_to_srgb_f32(sample) * levels).round();
        srgb_to_linear(encoded / levels)
    })
}

pub fn check_spatial_correspondence(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    t: &CorrespondenceThresholds,
) -> CoreResult<CorrespondenceMetrics> {
    check_correspondence(source, candidate, masks, plan, t, true)
}

/// A host proposal can contain full-strength colors before effective mask blending.
pub fn check_proposal_spatial_correspondence(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    t: &CorrespondenceThresholds,
) -> CoreResult<CorrespondenceMetrics> {
    check_correspondence(source, candidate, masks, plan, t, false)
}

fn check_correspondence(
    source: &CanonicalImage,
    candidate: &CanonicalImage,
    masks: &MaskBuffers,
    plan: &RegionColorPlan,
    t: &CorrespondenceThresholds,
    rendered: bool,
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
    let colors = material_factors(plan)?;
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
        if masks.protected(i) || (rendered && masks.a[i] == 0) {
            let changed = if source.bit_depth() == candidate.bit_depth() {
                source.pixel_bytes(i) != candidate.pixel_bytes(i)
            } else {
                alpha_changed(source, candidate, i)
                    || oklab_delta_e(linear_srgb_to_oklab(s), linear_srgb_to_oklab(g)) > 0.008
            };
            m.protected_changed_pixels += u64::from(changed);
            continue;
        }
        if rendered {
            m.protected_changed_pixels += u64::from(alpha_changed(source, candidate, i));
        }
        if masks.a[i] == 0 {
            continue;
        }
        if y <= t.ink_luminance && yg > y + t.ink_luminance {
            m.ink_detail_losses += 1;
        }
        let factor = colors.get(&masks.r[i]);
        if let Some(&factor) = factor {
            // The compositor only attenuates source RGB. The clipped palette
            // ratio alone cannot distinguish an unchanged channel from gain.
            // Compare rendered visible samples with the unattenuated bound at
            // the candidate bit depth, not with unquantized source floats.
            let rendered_gain = rendered
                && alpha_sample(source, i) != 0
                && g.into_iter().zip(s).any(|(actual, input)| actual > input)
                && {
                    let maximum =
                        encoded_baseline_rgb(s, y, [1.0; 3], masks.a[i], candidate.bit_depth());
                    g.into_iter()
                        .zip(maximum)
                        .any(|(actual, bound)| actual > bound + f32::EPSILON)
                };
            let palette_outlier = if y > 0.10 {
                let expected = if rendered {
                    let rgb = encoded_baseline_rgb(s, y, factor, masks.a[i], candidate.bit_depth());
                    std::array::from_fn(|c| (rgb[c] / s[c].max(0.015)).min(1.0))
                } else {
                    factor
                };
                let ratio = std::array::from_fn(|c| (g[c] / s[c].max(0.015)).min(1.0));
                oklab_delta_e(linear_srgb_to_oklab(ratio), linear_srgb_to_oklab(expected))
                    > t.region_delta_e
            } else {
                false
            };
            m.region_color_outliers += u64::from(rendered_gain || palette_outlier);
        }
        let factor = factor.copied().unwrap_or([1.0; 3]);
        let expected = baseline_luminance(s, y, factor, masks.a[i]);
        tone_ranges
            .entry(masks.r[i])
            .or_default()
            .add([y, expected, yg]);
        let [_, a, b] = linear_srgb_to_oklab(g);
        let expected_rgb = encoded_baseline_rgb(s, y, factor, masks.a[i], candidate.bit_depth());
        let [_, ea, eb] = linear_srgb_to_oklab(expected_rgb);
        let mut encoded_expected = None;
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
            let yj = relative_luminance(sj);
            let ds = y - yj;
            let dg = yg - relative_luminance(gj);
            let de = expected - baseline_luminance(sj, yj, factor, masks.a[j]);
            let [_, aj, bj] = linear_srgb_to_oklab(gj);
            let expected_neighbor =
                encoded_baseline_rgb(sj, yj, factor, masks.a[j], candidate.bit_depth());
            let [_, eaj, ebj] = linear_srgb_to_oklab(expected_neighbor);
            let expected_edge = if rendered {
                [ea - eaj, eb - ebj]
            } else {
                [0.0; 2]
            };
            if ds.abs() <= t.flat_luminance
                && (a - aj - expected_edge[0]).hypot(b - bj - expected_edge[1]) > t.chromatic_edge
            {
                m.novel_chromatic_edges += 1;
            }
            let collapse =
                ds.abs() > t.flat_luminance && dg.abs() < visible_contrast(ds.abs(), de.abs());
            // Energy and tonal range are unsigned: a swapped light/dark
            // edge can keep both while reversing the original structure.
            // Do not flag a direction already reversed by the approved
            // palette and coverage baseline.
            let reversed = ds.abs() > t.flat_luminance
                && de.abs() > t.flat_luminance
                && ds * de > 0.0
                && ds * dg < 0.0;
            if (dg - de).abs() > t.structure_gradient || collapse || reversed {
                m.structure_edge_mismatches += 1;
            }
            if collapse {
                m.ink_detail_losses += 1;
                lost_contrast = true;
            }
            if ds.abs() > t.flat_luminance {
                let center =
                    *encoded_expected.get_or_insert_with(|| relative_luminance(expected_rgb));
                let neighbor = relative_luminance(expected_neighbor);
                let expected_contrast = (center - neighbor)
                    .abs()
                    .max(MIN_VISIBLE_RETENTION * ds.abs());
                original_energy += f64::from(expected_contrast).powi(2);
                proposal_energy += f64::from(dg).powi(2);
            }
        }
    }
    let collapsed_regions = tone_ranges
        .values()
        .filter(|range| range.lost(0.25))
        .count() as u64;
    m.structure_edge_mismatches += collapsed_regions;
    m.ink_detail_losses += collapsed_regions;
    lost_contrast |= collapsed_regions != 0;
    visit_local_regions(masks, |_, pixels| {
        let factor = colors.get(&masks.r[pixels[0]]).copied().unwrap_or([1.0; 3]);
        let mut range = ToneRange::default();
        for &i in pixels {
            let s = source.linear_rgb(i);
            let y = relative_luminance(s);
            range.add([
                y,
                baseline_luminance(s, y, factor, masks.a[i]),
                relative_luminance(candidate.linear_rgb(i)),
            ]);
        }
        m.structure_edge_mismatches += u64::from(range.lost(0.25));
    });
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
