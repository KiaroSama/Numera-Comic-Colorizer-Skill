use crate::{ComposeOptions, MaskBuffers, relative_luminance};

const MIN_TONAL_SPAN: f32 = 0.05;
pub(crate) const MIN_VISIBLE_RETENTION: f32 = 0.05;
pub(crate) const FEATHER_PIXELS: usize = 8;

pub(crate) struct ToneRange {
    low: [f32; 3],
    high: [f32; 3],
}

impl Default for ToneRange {
    fn default() -> Self {
        Self {
            low: [f32::INFINITY; 3],
            high: [f32::NEG_INFINITY; 3],
        }
    }
}

impl ToneRange {
    pub(crate) fn add(&mut self, luminance: [f32; 3]) {
        for (channel, value) in luminance.into_iter().enumerate() {
            self.low[channel] = self.low[channel].min(value);
            self.high[channel] = self.high[channel].max(value);
        }
    }

    pub(crate) fn lost(&self, baseline_fraction: f32) -> bool {
        let [source, baseline, output] = std::array::from_fn(|i| self.high[i] - self.low[i]);
        source >= MIN_TONAL_SPAN
            && output < (baseline_fraction * baseline).max(MIN_VISIBLE_RETENTION * source)
    }
}

pub(crate) fn visible_contrast(source: f32, baseline: f32) -> f32 {
    (0.25 * baseline).max(MIN_VISIBLE_RETENTION * source)
}

pub(crate) fn baseline_luminance(rgb: [f32; 3], source: f32, factor: [f32; 3], alpha: u8) -> f32 {
    if source <= ComposeOptions::default().preserve_black_ink_threshold {
        source
    } else {
        let target = relative_luminance(std::array::from_fn(|c| rgb[c] * factor[c]));
        source + (target - source) * (f32::from(alpha) / 255.0)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ToneWindow {
    pub(crate) x: usize,
    pub(crate) y: usize,
    width: usize,
    height: usize,
}

impl ToneWindow {
    pub(crate) fn blend_weight(self, i: usize, width: usize, height: usize) -> u8 {
        let (x, y) = (i % width, i / width);
        let (right, bottom) = (self.x + self.width, self.y + self.height);
        let mut weight = FEATHER_PIXELS;
        for (internal, distance) in [
            (self.x != 0, x - self.x + 1),
            (self.y != 0, y - self.y + 1),
            (right != width, right - x),
            (bottom != height, bottom - y),
        ] {
            if internal {
                weight = weight.min(distance);
            }
        }
        weight as u8
    }
}

pub(crate) fn visit_local_regions(masks: &MaskBuffers, visit: impl FnMut(ToneWindow, &[usize])) {
    visit_local_regions_where(masks, |_| true, visit);
}

/// Exclude samples from both tonal evidence and component connectivity without
/// changing the persisted masks or the unfiltered QA traversal.
pub(crate) fn visit_local_regions_where(
    masks: &MaskBuffers,
    eligible: impl Fn(usize) -> bool,
    mut visit: impl FnMut(ToneWindow, &[usize]),
) {
    let (width, height) = (masks.width as usize, masks.height as usize);
    let mut visited = Vec::new();
    let mut component = Vec::new();
    for size in [32usize, 64, 128] {
        let (w, h) = (width.min(size), height.min(size));
        visit_windows(
            masks,
            &mut visited,
            &mut component,
            (w, h),
            size / 2,
            &eligible,
            &mut visit,
        );
        if w == width && h == height {
            break;
        }
    }
}

fn visit_windows(
    masks: &MaskBuffers,
    visited: &mut Vec<bool>,
    component: &mut Vec<usize>,
    (w, h): (usize, usize),
    step: usize,
    eligible: &impl Fn(usize) -> bool,
    visit: &mut impl FnMut(ToneWindow, &[usize]),
) {
    let (width, height) = (masks.width as usize, masks.height as usize);
    visited.resize(w * h, false);
    for y in (0..height - h).step_by(step).chain([height - h]) {
        for x in (0..width - w).step_by(step).chain([width - w]) {
            visited.fill(false);
            let window = ToneWindow {
                x,
                y,
                width: w,
                height: h,
            };
            let global = |i: usize| (y + i / w) * width + x + i % w;
            for start in 0..w * h {
                let i = global(start);
                if visited[start] || masks.a[i] == 0 || !eligible(i) {
                    continue;
                }
                let region = masks.r[i];
                component.clear();
                component.push(start);
                visited[start] = true;
                let mut cursor = 0;
                while cursor < component.len() {
                    let j = component[cursor];
                    for next in crate::field::neighbors(j, w, w * h).into_iter().flatten() {
                        if !visited[next] {
                            let k = global(next);
                            if masks.a[k] != 0 && masks.r[k] == region && eligible(k) {
                                visited[next] = true;
                                component.push(next);
                            }
                        }
                    }
                    component[cursor] = global(j);
                    cursor += 1;
                }
                if component.len() > 1 {
                    visit(window, component);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_local_regions_do_not_connect_across_invisible_samples() {
        let masks = MaskBuffers {
            width: 5,
            height: 1,
            p: vec![0; 5],
            e: vec![1; 5],
            u: vec![0; 5],
            a: vec![255; 5],
            r: vec![1; 5],
        };
        let mut connected = Vec::new();
        visit_local_regions(&masks, |_, pixels| connected.push(pixels.to_vec()));
        assert_eq!(connected, [vec![0, 1, 2, 3, 4]]);
        let mut visible = Vec::new();
        visit_local_regions_where(
            &masks,
            |i| i != 2,
            |_, pixels| visible.push(pixels.to_vec()),
        );
        assert_eq!(visible, [vec![0, 1], vec![3, 4]]);
    }
}
