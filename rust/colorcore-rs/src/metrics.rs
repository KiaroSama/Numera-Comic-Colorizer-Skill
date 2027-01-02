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

pub(crate) fn count_protected_pixel_diffs_validated(
    source: &CanonicalImage,
    output: &CanonicalImage,
    masks: &MaskBuffers,
    n: usize,
) -> u64 {
    let same_depth = source.bit_depth() == output.bit_depth();
    (0..n)
        .filter(|&i| {
            ((masks.protected(i) || masks.a[i] == 0)
                && source.pixel_bytes(i) != output.pixel_bytes(i))
                || if same_depth {
                    alpha_sample(source, i) != alpha_sample(output, i)
                } else {
                    alpha_changed(source, output, i)
                }
        })
        .count() as u64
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
    match depth {
        BitDepth::Rgba8 => std::array::from_fn(|c| {
            let sample = rgb[c] * (1.0 - blend * (1.0 - factor[c]));
            srgb_u8_to_linear(linear_to_srgb_u8(sample))
        }),
        BitDepth::Rgba16 => {
            let levels = f32::from(u16::MAX);
            std::array::from_fn(|c| {
                let sample = rgb[c] * (1.0 - blend * (1.0 - factor[c]));
                let encoded = (linear_to_srgb_f32(sample) * levels).round();
                srgb_to_linear(encoded / levels)
            })
        }
    }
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

#[derive(Clone, Copy, Default)]
struct QaCell {
    active: bool,
    region: u16,
    y: f32,
    yg: f32,
    expected: f32,
    a: f32,
    b: f32,
    ea: f32,
    eb: f32,
    encoded_lum: f32,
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
    let width = masks.width as usize;
    let height = masks.height as usize;
    let same_depth = source.bit_depth() == candidate.bit_depth();
    let cand_depth = candidate.bit_depth();
    let mut m = CorrespondenceMetrics::default();
    let mut tone_ranges = BTreeMap::<u16, ToneRange>::new();
    let mut lost_contrast = false;
    let mut original_energy = 0.0f64;
    let mut proposal_energy = 0.0f64;
    let mut src_lum = vec![0.0f32; n];
    let mut base_lum = vec![0.0f32; n];
    let mut cand_lum = vec![0.0f32; n];
    let mut cur_row = vec![QaCell::default(); width];
    let mut next_row = vec![QaCell::default(); width];
    let mut last_color: Option<(u16, Option<[f32; 3]>)> = None;

    let mut prep_row = |row_idx: usize,
                        out: &mut [QaCell],
                        m: &mut CorrespondenceMetrics,
                        tone_ranges: &mut BTreeMap<u16, ToneRange>| {
        let base = row_idx * width;
        for (col, cell) in out.iter_mut().enumerate().take(width) {
            let i = base + col;
            if masks.protected(i) || (rendered && masks.a[i] == 0) {
                let changed = if same_depth {
                    source.pixel_bytes(i) != candidate.pixel_bytes(i)
                } else {
                    let s = source.linear_rgb(i);
                    let g = candidate.linear_rgb(i);
                    alpha_changed(source, candidate, i)
                        || oklab_delta_e(linear_srgb_to_oklab(s), linear_srgb_to_oklab(g)) > 0.008
                };
                m.protected_changed_pixels += u64::from(changed);
                cell.active = false;
                continue;
            }
            if rendered {
                m.protected_changed_pixels += u64::from(alpha_changed(source, candidate, i));
            }
            if masks.a[i] == 0 {
                cell.active = false;
                continue;
            }
            let s = source.linear_rgb(i);
            let g = candidate.linear_rgb(i);
            let y = relative_luminance(s);
            let yg = relative_luminance(g);
            if y <= t.ink_luminance && yg > y + t.ink_luminance {
                m.ink_detail_losses += 1;
            }
            let region = masks.r[i];
            let factor_opt = match last_color {
                Some((prev, val)) if prev == region => val,
                _ => {
                    let val = colors.get(&region).copied();
                    last_color = Some((region, val));
                    val
                }
            };
            if let Some(factor) = factor_opt {
                let rendered_gain = rendered
                    && alpha_sample(source, i) != 0
                    && g.into_iter().zip(s).any(|(actual, input)| actual > input)
                    && {
                        let maximum = encoded_baseline_rgb(s, y, [1.0; 3], masks.a[i], cand_depth);
                        g.into_iter()
                            .zip(maximum)
                            .any(|(actual, bound)| actual > bound + f32::EPSILON)
                    };
                let palette_outlier = if y > 0.10 {
                    let expected = if rendered {
                        let rgb = encoded_baseline_rgb(s, y, factor, masks.a[i], cand_depth);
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
            let factor = factor_opt.unwrap_or([1.0; 3]);
            let expected = baseline_luminance(s, y, factor, masks.a[i]);
            src_lum[i] = y;
            base_lum[i] = expected;
            cand_lum[i] = yg;
            tone_ranges
                .entry(region)
                .or_default()
                .add([y, expected, yg]);
            let [_, a, b] = linear_srgb_to_oklab(g);
            let expected_rgb = encoded_baseline_rgb(s, y, factor, masks.a[i], cand_depth);
            let [_, ea, eb] = linear_srgb_to_oklab(expected_rgb);
            *cell = QaCell {
                active: true,
                region,
                y,
                yg,
                expected,
                a,
                b,
                ea,
                eb,
                encoded_lum: relative_luminance(expected_rgb),
            };
        }
    };

    if height > 0 {
        prep_row(0, &mut cur_row, &mut m, &mut tone_ranges);
    }
    let compare_pair = |c: &QaCell,
                        nj: &QaCell,
                        m: &mut CorrespondenceMetrics,
                        lost_contrast: &mut bool,
                        original_energy: &mut f64,
                        proposal_energy: &mut f64| {
        if !nj.active || c.region != nj.region {
            return;
        }
        let ds = c.y - nj.y;
        let dg = c.yg - nj.yg;
        let de = c.expected - nj.expected;
        let expected_edge = if rendered {
            [c.ea - nj.ea, c.eb - nj.eb]
        } else {
            [0.0; 2]
        };
        if ds.abs() <= t.flat_luminance
            && (c.a - nj.a - expected_edge[0]).hypot(c.b - nj.b - expected_edge[1])
                > t.chromatic_edge
        {
            m.novel_chromatic_edges += 1;
        }
        let collapse =
            ds.abs() > t.flat_luminance && dg.abs() < visible_contrast(ds.abs(), de.abs());
        let reversed = ds.abs() > t.flat_luminance
            && de.abs() > t.flat_luminance
            && ds * de > 0.0
            && ds * dg < 0.0;
        if (dg - de).abs() > t.structure_gradient || collapse || reversed {
            m.structure_edge_mismatches += 1;
        }
        if collapse {
            m.ink_detail_losses += 1;
            *lost_contrast = true;
        }
        if ds.abs() > t.flat_luminance {
            let expected_contrast = (c.encoded_lum - nj.encoded_lum)
                .abs()
                .max(MIN_VISIBLE_RETENTION * ds.abs());
            *original_energy += f64::from(expected_contrast).powi(2);
            *proposal_energy += f64::from(dg).powi(2);
        }
    };
    for row in 0..height {
        let has_next = row + 1 < height;
        if has_next {
            prep_row(row + 1, &mut next_row, &mut m, &mut tone_ranges);
        }
        for col in 0..width {
            let c = &cur_row[col];
            if !c.active {
                continue;
            }
            if col + 1 < width {
                compare_pair(
                    c,
                    &cur_row[col + 1],
                    &mut m,
                    &mut lost_contrast,
                    &mut original_energy,
                    &mut proposal_energy,
                );
            }
            if has_next {
                compare_pair(
                    c,
                    &next_row[col],
                    &mut m,
                    &mut lost_contrast,
                    &mut original_energy,
                    &mut proposal_energy,
                );
            }
        }
        if has_next {
            std::mem::swap(&mut cur_row, &mut next_row);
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
        let mut range = ToneRange::default();
        for &i in pixels {
            range.add([src_lum[i], base_lum[i], cand_lum[i]]);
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
