//! Deterministic geometry in source coordinates. Zero is always the background label.
use crate::MaskBuffers;
use colorcore_rs::{BitDepth, CanonicalImage, ComposeOptions, relative_luminance};
use colorizer_ir::{ColorizerError, ColorizerResult};
use image::{DynamicImage, GenericImageView};
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU32,
};

pub(crate) fn validate_labels(masks: &MaskBuffers) -> ColorizerResult<usize> {
    let n = masks
        .validate()
        .map_err(|e| ColorizerError::Validation(e.to_string()))?;
    if masks
        .e
        .iter()
        .zip(&masks.r)
        .any(|(&e, &label)| (e == 0) != (label == 0))
    {
        return Err(ColorizerError::Validation(
            "editable mask and region labels disagree".into(),
        ));
    }
    Ok(n)
}

// Two raster sweeps compute the city-block distance to the nearest inadmissible
// sample, region boundary or page exterior. A boundary pixel has clearance one.
fn clearance(masks: &MaskBuffers, enabled: impl Fn(usize) -> bool) -> Vec<u16> {
    let width = masks.width as usize;
    let n = masks.r.len();
    let mut d = vec![0u16; n];
    for i in 0..n {
        let id = masks.r[i];
        if id == 0 || !enabled(i) {
            continue;
        }
        let left = if !i.is_multiple_of(width) && masks.r[i - 1] == id {
            d[i - 1]
        } else {
            0
        };
        let up = if i >= width && masks.r[i - width] == id {
            d[i - width]
        } else {
            0
        };
        d[i] = left.min(up).saturating_add(1);
    }
    for i in (0..n).rev() {
        if d[i] <= 1 {
            continue;
        }
        let id = masks.r[i];
        let right = if !(i + 1).is_multiple_of(width) && masks.r[i + 1] == id {
            d[i + 1]
        } else {
            0
        };
        let down = if i + width < n && masks.r[i + width] == id {
            d[i + width]
        } else {
            0
        };
        d[i] = d[i].min(right.min(down).saturating_add(1));
    }
    d
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct InteriorPoint {
    pub xy: [u32; 2],
    pub clearance: u16,
    pub active_pixels: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RegionInteriorPoints {
    pub primary: InteriorPoint,
    pub additional: Vec<InteriorPoint>,
}

fn hint_clearance(source: &CanonicalImage, masks: &MaskBuffers) -> ColorizerResult<Vec<u16>> {
    validate_labels(masks)?;
    if source.dimensions() != (masks.width, masks.height) {
        return Err(ColorizerError::Validation(
            "hint source and mask dimensions differ".into(),
        ));
    }
    let ink_floor = ComposeOptions::default().preserve_black_ink_threshold;
    Ok(clearance(masks, |i| {
        let pixel = source.pixel_bytes(i);
        let visible = match source.bit_depth() {
            BitDepth::Rgba8 => pixel[3] != 0,
            BitDepth::Rgba16 => pixel[6] != 0 || pixel[7] != 0,
        };
        masks.a[i] != 0 && visible && relative_luminance(source.linear_rgb(i)) > ink_floor
    }))
}

fn primary_points(masks: &MaskBuffers, distances: &[u16]) -> BTreeMap<u16, InteriorPoint> {
    let mut points = BTreeMap::new();
    let width = masks.width as usize;
    for (i, &distance) in distances.iter().enumerate() {
        if distance == 0 {
            continue;
        }
        let point = points.entry(masks.r[i]).or_insert(InteriorPoint {
            xy: [0, 0],
            clearance: 0,
            active_pixels: 0,
        });
        point.active_pixels += 1;
        if distance > point.clearance {
            point.xy = [(i % width) as u32, (i / width) as u32];
            point.clearance = distance;
        }
    }
    points
}

/// Selects visible positive-coverage points above the native compositor's ink floor,
/// breaking equal-distance ties by (y, x).
pub fn interior_points(
    source: &CanonicalImage,
    masks: &MaskBuffers,
) -> ColorizerResult<BTreeMap<u16, InteriorPoint>> {
    Ok(primary_points(masks, &hint_clearance(source, masks)?))
}

/// Keeps the primary hint and samples a grid of at most 12 points per region.
/// Each grid stride is at least `spacing` pixels in source coordinates.
pub fn spaced_interior_points(
    source: &CanonicalImage,
    masks: &MaskBuffers,
    spacing: NonZeroU32,
) -> ColorizerResult<BTreeMap<u16, RegionInteriorPoints>> {
    let distances = hint_clearance(source, masks)?;
    let mut points: BTreeMap<_, _> = primary_points(masks, &distances)
        .into_iter()
        .map(|(label, primary)| {
            let points = RegionInteriorPoints {
                primary,
                additional: Vec::new(),
            };
            (label, points)
        })
        .collect();
    // A grid anchored to the primary point stays within four columns and three rows.
    let strides: BTreeMap<_, _> = crate::regions::census(masks)?
        .into_iter()
        .map(|region| {
            let [_, _, width, height] = region.bounds;
            let step_x = spacing.get().max(width.div_ceil(4));
            let step_y = spacing.get().max(height.div_ceil(3));
            (region.id, [step_x, step_y])
        })
        .collect();
    let width = masks.width as usize;
    for (i, &distance) in distances.iter().enumerate() {
        if distance < 2 {
            continue;
        }
        let label = masks.r[i];
        let (Some(region), Some(&[step_x, step_y])) = (points.get_mut(&label), strides.get(&label))
        else {
            continue;
        };
        let xy = [(i % width) as u32, (i / width) as u32];
        let [primary_x, primary_y] = region.primary.xy;
        if xy != region.primary.xy
            && xy[0].abs_diff(primary_x).is_multiple_of(step_x)
            && xy[1].abs_diff(primary_y).is_multiple_of(step_y)
        {
            region.additional.push(InteriorPoint {
                xy,
                clearance: distance,
                active_pixels: region.primary.active_pixels,
            });
        }
    }
    Ok(points)
}

struct Grow<'a> {
    width: usize,
    prior: &'a [u16],
    labels: Vec<u16>,
    queue: VecDeque<u32>,
    used: Vec<bool>,
    seeded: Vec<bool>,
    next: usize,
}

impl Grow<'_> {
    fn neighbors(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let w = self.width;
        [
            (!i.is_multiple_of(w)).then(|| i - 1),
            (i >= w).then(|| i - w),
            (!(i + 1).is_multiple_of(w)).then_some(i + 1),
            (i + w < self.prior.len()).then_some(i + w),
        ]
        .into_iter()
        .flatten()
    }

    fn grow(&mut self, allowed: &impl Fn(usize) -> bool) {
        while let Some(i) = self.queue.pop_front() {
            let i = i as usize;
            for j in self.neighbors(i) {
                if self.labels[j] == 0 && self.prior[j] == self.prior[i] && allowed(j) {
                    self.labels[j] = self.labels[i];
                    self.queue.push_back(j as u32);
                }
            }
        }
    }

    fn seed_components(&mut self, allowed: impl Fn(usize) -> bool) -> ColorizerResult<()> {
        for i in 0..self.prior.len() {
            let original = self.prior[i];
            if original == 0 || self.labels[i] != 0 || !allowed(i) {
                continue;
            }
            let id = if self.seeded[usize::from(original)] {
                while self.next < self.used.len() && self.used[self.next] {
                    self.next += 1;
                }
                let label = u16::try_from(self.next).map_err(|_| {
                    ColorizerError::BudgetExhausted("editable flat count exceeds 65535".into())
                })?;
                self.next += 1;
                label
            } else {
                self.seeded[usize::from(original)] = true;
                original
            };
            self.labels[i] = id;
            self.queue.push_back(i as u32);
            self.grow(&allowed);
        }
        Ok(())
    }

    fn expand(&mut self, allowed: impl Fn(usize) -> bool) {
        // Seed only the frontier in raster order to bound memory on large solid flats.
        for i in 0..self.labels.len() {
            if self.labels[i] != 0
                && self
                    .neighbors(i)
                    .any(|j| self.labels[j] == 0 && self.prior[j] == self.prior[i] && allowed(j))
            {
                self.queue.push_back(i as u32);
            }
        }
        self.grow(&allowed);
    }
}

/// Contracts light editable areas into four-connected cores, then regrows them
/// without crossing prior labels. Narrow openings can separate larger core areas.
/// The returned raster covers exactly E, including thin features and dark ink.
pub fn refine_labels(
    source: &DynamicImage,
    masks: &MaskBuffers,
    radius: u8,
    ink_threshold: u8,
) -> ColorizerResult<Vec<u16>> {
    let n = validate_labels(masks)?;
    if source.dimensions() != (masks.width, masks.height) || !(1..=16).contains(&radius) {
        return Err(ColorizerError::Validation(
            "flatting requires source dimensions and a radius of 1 through 16 pixels".into(),
        ));
    }
    let luma = source.to_luma8();
    let light = |i: usize| luma.as_raw()[i] > ink_threshold;
    let distances = clearance(masks, light);
    let mut used = vec![false; 1 + usize::from(u16::MAX)];
    for &id in &masks.r {
        used[usize::from(id)] = true;
    }
    let mut grow = Grow {
        width: masks.width as usize,
        prior: &masks.r,
        labels: vec![0; n],
        queue: VecDeque::new(),
        seeded: vec![false; used.len()],
        used,
        next: 1,
    };
    grow.seed_components(|i| distances[i] > u16::from(radius))?;
    drop(distances);
    grow.expand(light);
    // Tiny disconnected light flecks (including screentone dots) do not seed a flat.
    grow.expand(|_| true);
    grow.seed_components(|_| true)?;
    Ok(grow.labels)
}
