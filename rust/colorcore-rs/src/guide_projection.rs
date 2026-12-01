//! Register a host color field against the destination scan using reviewed panel landmarks.
use crate::{BitDepth, CanonicalImage, CoreError, CoreResult};

mod recovery;

pub type Landmarks = [[f64; 2]; 3];

/// Coordinates refer to pixel centers. Rectangles are half-open in the target scan.
pub struct GuidePanel {
    pub bounds: [u32; 4],
    pub target: Landmarks,
    pub donor: Landmarks,
    pub guide: Landmarks,
}

pub struct GuideInputs<'a> {
    pub target: &'a CanonicalImage,
    pub donor: &'a CanonicalImage,
    pub guide: &'a CanonicalImage,
    pub art: &'a [u8],
    pub target_guard: &'a [u8],
    pub donor_guard: &'a [u8],
    pub panels: &'a [GuidePanel],
}

pub struct ProjectedGuide {
    pub candidate: CanonicalImage,
    pub support: Vec<u8>,
    pub verified_neutral_pixels: usize,
    pub recovered_donor_mark_pixels: usize,
}

fn frame(p: Landmarks) -> ([f64; 2], [f64; 2], f64) {
    let x = [p[1][0] - p[0][0], p[1][1] - p[0][1]];
    let y = [p[2][0] - p[0][0], p[2][1] - p[0][1]];
    (x, y, x[0] * y[1] - x[1] * y[0])
}

fn validate_points(p: Landmarks, [x, y, w, h]: [u32; 4]) -> CoreResult<()> {
    if p.iter().any(|q| {
        !q.iter().all(|v| v.is_finite())
            || q[0] < f64::from(x)
            || q[1] < f64::from(y)
            || q[0] > f64::from(x + w - 1)
            || q[1] > f64::from(y + h - 1)
    }) || frame(p).2.abs() < 1.0
    {
        return Err(CoreError::Invalid(
            "invalid or collinear guide control points",
        ));
    }
    Ok(())
}

fn validate_mask(mask: &[u8], img: &CanonicalImage) -> CoreResult<()> {
    if mask.len() != img.bytes().len() / img.bit_depth().bytes_per_pixel()
        || mask.iter().any(|v| !matches!(v, 0 | 255))
    {
        return Err(CoreError::Invalid("invalid binary source mask"));
    }
    Ok(())
}

struct Map {
    origin: [f64; 2],
    dx: [f64; 2],
    dy: [f64; 2],
}
impl Map {
    fn new(from: Landmarks, to: Landmarks) -> CoreResult<Self> {
        let (x, y, det) = frame(from);
        let (a, b, d) = frame(to);
        if d.signum() != det.signum() {
            return Err(CoreError::Invalid("mirrored guide registration"));
        }
        let dx = std::array::from_fn(|i| (a[i] * y[1] - b[i] * x[1]) / det);
        let dy = std::array::from_fn(|i| (b[i] * x[0] - a[i] * y[0]) / det);
        let origin = std::array::from_fn(|i| to[0][i] - from[0][0] * dx[i] - from[0][1] * dy[i]);
        Ok(Self { origin, dx, dy })
    }
    fn index(&self, x: u32, y: u32, img: &CanonicalImage) -> Option<usize> {
        let sample = |i: usize| {
            (self.origin[i] + self.dx[i] * f64::from(x) + self.dy[i] * f64::from(y)).round()
        };
        let (x, y) = (sample(0), sample(1));
        (x >= 0. && y >= 0. && x < f64::from(img.width()) && y < f64::from(img.height()))
            .then(|| y as usize * img.width() as usize + x as usize)
    }
}

fn samples(img: &CanonicalImage, i: usize) -> [u8; 4] {
    let p = img.pixel_bytes(i);
    std::array::from_fn(|c| match img.bit_depth() {
        BitDepth::Rgba8 => p[c],
        BitDepth::Rgba16 => {
            let original = u16::from_le_bytes([p[c * 2], p[c * 2 + 1]]);
            // Alpha is only a visibility flag here. Preserve every nonzero native alpha.
            if c == 3 {
                u8::from(original != 0)
            } else {
                ((u32::from(original) + 128) / 257) as u8
            }
        }
    })
}

fn gray(p: [u8; 4]) -> u8 {
    ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114 + 500) / 1000) as u8
}

/// The color field can only attenuate existing samples. A destination pixel supplies its own tone.
pub fn attenuate_guide_sample(source: u16, gray: u8, weight: u8) -> u16 {
    let strength = ((f64::from(gray) - 27.) / 37.).clamp(0., 1.);
    (f64::from(source) * (1. - (f64::from(weight) / 255.).min(0.86) * strength)).round_ties_even()
        as u16
}

fn weights(hint: [u8; 4]) -> [u8; 3] {
    let peak = hint[0].max(hint[1]).max(hint[2]);
    let strength = ((f64::from(peak) - 15.) / 45.).clamp(0., 1.) * 0.91;
    std::array::from_fn(|c| {
        (255. * f64::from(peak - hint[c]) / f64::from(peak.max(75)) * strength).round_ties_even()
            as u8
    })
}

fn tint(source: &[u8], out: &mut [u8], weights: [u8; 3], g: u8) -> bool {
    for (c, weight) in weights.into_iter().enumerate() {
        if source.len() == 4 {
            out[c] = attenuate_guide_sample(u16::from(source[c]), g, weight) as u8;
        } else {
            let i = c * 2;
            let v = u16::from_le_bytes([source[i], source[i + 1]]);
            out[i..i + 2].copy_from_slice(&attenuate_guide_sample(v, g, weight).to_le_bytes());
        }
    }
    out != source
}

/// Produce destination-native chroma and per-pixel support. Alpha, source ink and guards take precedence.
pub fn project_guide(input: GuideInputs<'_>) -> CoreResult<ProjectedGuide> {
    let GuideInputs {
        target,
        donor,
        guide,
        art,
        target_guard,
        donor_guard,
        panels,
    } = input;
    validate_mask(art, target)?;
    validate_mask(target_guard, target)?;
    validate_mask(donor_guard, donor)?;
    if panels.is_empty() || panels.len() > 256 {
        return Err(CoreError::Invalid("one to 256 guide panels required"));
    }
    let mut bounds = Vec::<[u32; 4]>::new();
    let mut output = target.bytes().to_owned();
    let mut support = vec![0; art.len()];
    let mut neutral = 0;
    let mut recovered = 0;
    for panel in panels {
        let [x, y, w, h] = panel.bounds;
        if w < 2
            || h < 2
            || w > target.width()
            || h > target.height()
            || x > target.width() - w
            || y > target.height() - h
            || bounds
                .iter()
                .any(|&[a, b, c, d]| x < a + c && a < x + w && y < b + d && b < y + h)
        {
            return Err(CoreError::Invalid("overlapping or invalid guide panel"));
        }
        bounds.push(panel.bounds);
        validate_points(panel.target, panel.bounds)?;
        validate_points(panel.donor, [0, 0, donor.width(), donor.height()])?;
        validate_points(panel.guide, [0, 0, guide.width(), guide.height()])?;
        let dm = Map::new(panel.target, panel.donor)?;
        let gm = Map::new(panel.target, panel.guide)?;
        let sampler = recovery::PanelSampler {
            input: &input,
            bounds: panel.bounds,
            dm,
            gm,
        };
        for yy in y..y + h {
            for xx in x..x + w {
                let i = yy as usize * target.width() as usize + xx as usize;
                if art[i] == 0 || target_guard[i] != 0 {
                    continue;
                }
                let t = samples(target, i);
                let g = gray(t);
                if g <= 32 || t[3] == 0 {
                    continue;
                }
                let Some((weight, from_mark)) = sampler.weights_at(xx, yy, g) else {
                    continue;
                };
                let p = target.pixel_bytes(i);
                let offset = i * p.len();
                if tint(p, &mut output[offset..offset + p.len()], weight, g) {
                    recovered += usize::from(from_mark);
                    support[i] = 255;
                } else {
                    neutral += 1;
                }
            }
        }
    }
    Ok(ProjectedGuide {
        candidate: CanonicalImage::new(
            target.width(),
            target.height(),
            target.bit_depth(),
            output,
        )?,
        support,
        verified_neutral_pixels: neutral,
        recovered_donor_mark_pixels: recovered,
    })
}
