use super::{GuideInputs, Map, gray, samples, weights};

pub(super) struct PanelSampler<'a> {
    pub(super) input: &'a GuideInputs<'a>,
    pub(super) bounds: [u32; 4],
    pub(super) dm: Map,
    pub(super) gm: Map,
}

impl PanelSampler<'_> {
    fn direct(&self, x: u32, y: u32, donor_index: usize) -> Option<[u8; 3]> {
        let source = samples(self.input.donor, donor_index);
        let hint = samples(self.input.guide, self.gm.index(x, y, self.input.guide)?);
        (source[3] != 0 && hint[3] != 0 && gray(source) > 32).then(|| weights(hint))
    }
    fn same_material(&self, x: u32, y: u32, tone: u8) -> bool {
        let i = y as usize * self.input.target.width() as usize + x as usize;
        let p = samples(self.input.target, i);
        let g = gray(p);
        self.input.art[i] != 0
            && self.input.target_guard[i] == 0
            && p[3] != 0
            && g > 32
            && g.abs_diff(tone) <= 16
    }
    fn probe(&self, point: [u32; 2], direction: [i32; 2], tone: u8) -> Option<[u8; 3]> {
        let [xmin, ymin, width, height] = self.bounds;
        let radius = (self.input.target.height() / 120).clamp(6, 18);
        let [mut x, mut y] = point;
        let [dx, dy] = direction;
        for _ in 0..radius {
            let nx = x.checked_add_signed(dx)?;
            let ny = y.checked_add_signed(dy)?;
            if nx < xmin
                || nx >= xmin + width
                || ny < ymin
                || ny >= ymin + height
                || !self.same_material(nx, ny, tone)
            {
                return None;
            }
            // A diagonal probe must not cut around the corner of a target line or mark.
            if dx != 0
                && dy != 0
                && (!self.same_material(nx, y, tone) || !self.same_material(x, ny, tone))
            {
                return None;
            }
            let d = self.dm.index(nx, ny, self.input.donor)?;
            if self.input.donor_guard[d] == 0 {
                return self.direct(nx, ny, d);
            }
            (x, y) = (nx, ny);
        }
        None
    }
    pub(super) fn weights_at(&self, x: u32, y: u32, tone: u8) -> Option<([u8; 3], bool)> {
        let d = self.dm.index(x, y, self.input.donor)?;
        self.gm.index(x, y, self.input.guide)?;
        if self.input.donor_guard[d] == 0 {
            return self.direct(x, y, d).map(|w| (w, false));
        }
        let mut min = [255u8; 3];
        let mut max = [0u8; 3];
        let mut sums = [0u16; 3];
        let mut pairs = 0;
        let mut points = 0u16;
        // Two opposing pairs are necessary. Even one available conflicting sample vetoes recovery.
        for [dx, dy] in [[1, 0], [0, 1], [1, 1], [1, -1]] {
            let a = self.probe([x, y], [dx, dy], tone);
            let b = self.probe([x, y], [-dx, -dy], tone);
            if a.is_some() && b.is_some() {
                pairs += 1;
            }
            for weights in [a, b].into_iter().flatten() {
                points += 1;
                for (i, w) in weights.into_iter().enumerate() {
                    min[i] = min[i].min(w);
                    max[i] = max[i].max(w);
                    if max[i] - min[i] > 12 {
                        return None;
                    }
                    sums[i] += u16::from(w);
                }
            }
        }
        (pairs >= 2).then(|| (sums.map(|sum| ((sum + points / 2) / points) as u8), true))
    }
}
