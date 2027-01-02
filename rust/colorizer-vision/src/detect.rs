use crate::{
    Rect,
    crops::{overlaps, pad, union},
};
use colorizer_ir::{ColorizerError, ColorizerResult};
use image::{DynamicImage, GrayImage};
use imageproc::region_labelling::{Connectivity, connected_components};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectionKind {
    Balloon,
    OpenBalloon,
    TextOrMark,
    Border,
    Gutter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtectionShape {
    pub bounds: Rect,
    pub kind: ProtectionKind,
}
#[derive(Clone, Debug)]
pub struct Detection {
    pub shapes: Vec<ProtectionShape>,
    pub protected: Vec<u8>,
    pub uncertain: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Component {
    bounds: Rect,
    area: u32,
}

fn census(labels: &image::ImageBuffer<image::Luma<u32>, Vec<u32>>) -> Vec<(u32, Component)> {
    let width = labels.width() as usize;
    let height = labels.height() as usize;
    let raw = labels.as_raw();
    let mut components = Vec::<Component>::new();
    for y in 0..height {
        let row = &raw[y * width..(y + 1) * width];
        let yu = y as u32;
        for (x, &k) in row.iter().enumerate() {
            if k == 0 {
                continue;
            }
            let idx = k as usize;
            if idx >= components.len() {
                components.resize(
                    idx + 1,
                    Component {
                        bounds: [0, 0, 0, 0],
                        area: 0,
                    },
                );
            }
            let xu = x as u32;
            let row = &mut components[idx];
            if row.area == 0 {
                row.bounds = [xu, yu, 1, 1];
            } else {
                row.bounds = union(row.bounds, [xu, yu, 1, 1]);
            }
            row.area += 1;
        }
    }
    components
        .into_iter()
        .enumerate()
        .skip(1)
        .filter(|(_, c)| c.area > 0)
        .map(|(id, c)| (id as u32, c))
        .collect()
}

fn paint(mask: &mut [u8], width: u32, rect: Rect) {
    let [x, y, w, h] = rect;
    for row in y..y + h {
        let start = (row * width + x) as usize;
        mask[start..start + w as usize].fill(255);
    }
}

fn enclosing_extent(
    labels: &image::ImageBuffer<image::Luma<u32>, Vec<u32>>,
    label: u32,
    rect: Rect,
    mask: &mut [u8],
    halo: u32,
) {
    let [x, y, w, h] = rect;
    let size = [labels.width(), labels.height()];
    for row in y..y + h {
        let first = (x..x + w).find(|&col| labels.get_pixel(col, row).0[0] == label);
        let last = (x..x + w).rfind(|&col| labels.get_pixel(col, row).0[0] == label);
        if let (Some(left), Some(right)) = (first, last) {
            paint(
                mask,
                size[0],
                pad([left, row, right - left + 1, 1], halo, size),
            );
        }
    }
}

fn within_page([x, y, w, h]: Rect, [width, height]: [u32; 2]) -> bool {
    let [w, h, width, height] = [w, h, width, height].map(u64::from);
    x > 0
        && y > 0
        && u64::from(x) + w < width
        && u64::from(y) + h < height
        && w * 100 <= width * 85
        && h * 100 <= height * 85
        && w * h * 100 <= width * height * 80
}

fn is_balloon_outline(
    labels: &image::ImageBuffer<image::Luma<u32>, Vec<u32>>,
    label: u32,
    c: Component,
) -> bool {
    let [x, y, w, h] = c.bounds;
    if w < 9
        || h < 7
        || c.area * 2 >= w * h
        || !within_page(c.bounds, [labels.width(), labels.height()])
        || w > 5 * h
        || h > 4 * w
    {
        return false;
    }
    // A bounded outline must surround both axes and leave a real interior.
    let hit = |a, b| labels.get_pixel(a, b).0[0] == label;
    let mx = x + w / 2;
    let my = y + h / 2;
    (x..x + w / 3).any(|a| hit(a, my))
        && (x + 2 * w / 3..x + w).any(|a| hit(a, my))
        && (y..y + h / 3).any(|b| hit(mx, b))
        && (y + 2 * h / 3..y + h).any(|b| hit(mx, b))
        && !hit(mx, my)
        && (x + w / 3..x + 2 * w / 3).filter(|&a| !hit(a, my)).count() >= (w / 5) as usize
}

fn marks(
    mask: &mut [u8],
    shapes: &mut Vec<ProtectionShape>,
    glyphs: Vec<Rect>,
    size: [u32; 2],
    halo: u32,
) {
    let mut clusters: Vec<(Rect, u32)> = Vec::new();
    // Sorted row order limits clustering to physically adjacent marks.
    let mut glyphs = glyphs;
    glyphs.sort_by_key(|r| (r[1], r[0]));
    for b in glyphs {
        if let Some((bounds, count)) = clusters.iter_mut().rev().take(64).find(|(r, _)| {
            r[2].max(b[2]) <= 8 * r[2].min(b[2]).max(1)
                && overlaps(pad(*r, 3, size), b)
                && union(*r, b)[2] <= 96
                && union(*r, b)[3] <= 96
        }) {
            *bounds = union(*bounds, b);
            *count += 1;
        } else {
            clusters.push((b, 1));
        }
    }
    for (bounds, count) in clusters {
        if count >= 2 || (bounds[2] <= 22 && bounds[3] <= 22) {
            let bounds = pad(bounds, halo, size);
            paint(mask, size[0], bounds);
            shapes.push(ProtectionShape {
                bounds,
                kind: ProtectionKind::TextOrMark,
            });
        }
    }
}

fn whiten_clear_pixels<T: Default + PartialEq>(luma: &mut GrayImage, raw: &[T], channels: usize) {
    let zero = T::default();
    for (gray, pixel) in luma.pixels_mut().zip(raw.chunks_exact(channels)) {
        if pixel[channels - 1] == zero {
            gray.0[0] = 255;
        }
    }
}

pub fn detect_protection(img: &DynamicImage, halo: u32) -> ColorizerResult<Detection> {
    let size = [img.width(), img.height()];
    let pixels = u64::from(size[0]) * u64::from(size[1]);
    if pixels == 0 || pixels > 64 * 1024 * 1024 || !(1..=2).contains(&halo) {
        return Err(ColorizerError::Validation(
            "invalid protection geometry or halo".into(),
        ));
    }
    let mut luma = img.to_luma8();
    // Fully transparent RGB has no visible meaning. Use paper white in the
    // detector only, preserving source pixels and every nonzero native alpha.
    // Inspect the existing buffers directly (including 16-bit/float alpha)
    // instead of allocating another full-page image or rounding alpha to u8.
    match img {
        DynamicImage::ImageLumaA8(pixels) => whiten_clear_pixels(&mut luma, pixels.as_raw(), 2),
        DynamicImage::ImageLumaA16(pixels) => whiten_clear_pixels(&mut luma, pixels.as_raw(), 2),
        DynamicImage::ImageRgba8(pixels) => whiten_clear_pixels(&mut luma, pixels.as_raw(), 4),
        DynamicImage::ImageRgba16(pixels) => whiten_clear_pixels(&mut luma, pixels.as_raw(), 4),
        DynamicImage::ImageRgba32F(pixels) => whiten_clear_pixels(&mut luma, pixels.as_raw(), 4),
        _ => {}
    }
    let threshold = imageproc::contrast::otsu_level(&luma).clamp(20, 235);
    let mut protected = vec![0; pixels as usize];
    let mut uncertain = vec![0; pixels as usize];
    let mut shapes = Vec::new();
    let mut glyphs = Vec::new();
    let luma_raw = luma.as_raw();
    let w = size[0] as usize;
    let h = size[1] as usize;
    let mut binary = GrayImage::new(size[0], size[1]);
    for pass in 0..3 {
        let bin_raw = binary.as_mut();
        match pass {
            0 => {
                for (dst, &v) in bin_raw.iter_mut().zip(luma_raw) {
                    *dst = if v <= threshold { 255 } else { 0 };
                }
            }
            1 => {
                for (dst, &v) in bin_raw.iter_mut().zip(luma_raw) {
                    *dst = if v > threshold { 255 } else { 0 };
                }
            }
            _ => {
                for y in 0..h {
                    let row = y * w;
                    let up = y.saturating_sub(1) * w;
                    let down = (y + 1).min(h - 1) * w;
                    for x in 0..w {
                        let v = luma_raw[row + x];
                        let left = luma_raw[row + x.saturating_sub(1)];
                        let right = luma_raw[row + (x + 1).min(w - 1)];
                        let top = luma_raw[up + x];
                        let bot = luma_raw[down + x];
                        bin_raw[row + x] = if v.abs_diff(left) >= 40
                            || v.abs_diff(right) >= 40
                            || v.abs_diff(top) >= 40
                            || v.abs_diff(bot) >= 40
                        {
                            255
                        } else {
                            0
                        };
                    }
                }
            }
        }
        let labels = connected_components(&binary, Connectivity::Eight, image::Luma([0]));
        let components = census(&labels);
        for (id, c) in components {
            let [x, y, w, h] = c.bounds;
            if is_balloon_outline(&labels, id, c) {
                let mask = if w > size[0] / 2 || h > size[1] / 2 {
                    &mut uncertain
                } else {
                    &mut protected
                };
                enclosing_extent(&labels, id, c.bounds, mask, halo);
                shapes.push(ProtectionShape {
                    bounds: pad(c.bounds, halo, size),
                    kind: ProtectionKind::Balloon,
                });
            } else if (w >= size[0] / 2 && h <= 4 && w >= 8)
                || (h >= size[1] / 2 && w <= 4 && h >= 8)
            {
                let bounds = pad(c.bounds, halo, size);
                paint(&mut protected, size[0], bounds);
                shapes.push(ProtectionShape {
                    bounds,
                    kind: ProtectionKind::Border,
                });
            } else if w >= 9
                && h >= 7
                && within_page(c.bounds, size)
                && w <= 5 * h
                && h <= 4 * w
                && c.area * 4 <= w * h
                && (x..x + w)
                    .filter(|&col| labels.get_pixel(col, y + h / 2).0[0] == id)
                    .count()
                    >= 1
                && (y..y + h)
                    .filter(|&row| labels.get_pixel(x + w / 2, row).0[0] == id)
                    .count()
                    >= 1
            {
                let bounds = pad(c.bounds, halo, size);
                let mask = if w > size[0] / 3 || h > size[1] / 3 {
                    &mut uncertain
                } else {
                    &mut protected
                };
                paint(mask, size[0], bounds);
                shapes.push(ProtectionShape {
                    bounds,
                    kind: ProtectionKind::OpenBalloon,
                });
            } else if c.area >= 2
                && w <= 40
                && h <= 40
                && w <= size[0] / 3
                && h <= size[1] / 3
                && (c.area * 5 >= w * h || w <= 4 || h <= 4)
            {
                glyphs.push(c.bounds);
            } else if c.area == 1 && x > 0 && y > 0 && x + 1 < size[0] && y + 1 < size[1] {
                uncertain[(y * size[0] + x) as usize] = 255;
            }
        }
    }
    glyphs.sort_unstable();
    glyphs.dedup();
    marks(&mut protected, &mut shapes, glyphs, size, halo);
    for horizontal in [true, false] {
        let (lines, along) = if horizontal { (h, w) } else { (w, h) };
        let clear = |line: usize| {
            if horizontal {
                luma_raw[line * w..(line + 1) * w].iter().all(|&v| v >= 250)
            } else {
                (0..h).all(|y| luma_raw[y * w + line] >= 250)
            }
        };
        let mut pos = 0;
        while pos < lines {
            if !clear(pos) {
                pos += 1;
                continue;
            }
            let start = pos;
            while pos < lines && clear(pos) {
                pos += 1;
            }
            if pos - start >= 2 && pos - start <= lines / 6 && (start > 0 || pos < lines) {
                let bounds = if horizontal {
                    [0, start as u32, along as u32, (pos - start) as u32]
                } else {
                    [start as u32, 0, (pos - start) as u32, along as u32]
                };
                let bounds = pad(bounds, halo, size);
                paint(&mut protected, size[0], bounds);
                shapes.push(ProtectionShape {
                    bounds,
                    kind: ProtectionKind::Gutter,
                });
            }
        }
    }
    Ok(Detection {
        shapes,
        protected,
        uncertain,
    })
}
