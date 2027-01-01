use crate::{Rect, crops::checked};
use colorizer_ir::{ColorizerError, ColorizerResult, Sha256Digest};
use image::{DynamicImage, ImageFormat};
use std::{io::Cursor, path::Path};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RobustSwatch {
    pub srgb: [u8; 3],
    pub linear_rgb: [f32; 3],
    pub oklab: [f32; 3],
    pub sample_count: u64,
}

/// Encode a checked reference crop without publishing an artifact.
pub fn encode_reference_crop(img: &DynamicImage, rect: Rect) -> ColorizerResult<Vec<u8>> {
    let [x, y, w, h] = checked(rect, [img.width(), img.height()])?;
    let mut bytes = Cursor::new(Vec::new());
    img.crop_imm(x, y, w, h)
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|e| ColorizerError::Validation(e.to_string()))?;
    let payload = bytes.into_inner();
    if payload.len() as u64 > colorizer_ir::Page::MAX_INPUT_BYTES {
        return Err(ColorizerError::BudgetExhausted("reference PNG size".into()));
    }
    Ok(payload)
}

pub fn extract_reference_crop(
    img: &DynamicImage,
    rect: Rect,
    out_path: impl AsRef<Path>,
) -> ColorizerResult<Sha256Digest> {
    let payload = encode_reference_crop(img, rect)?;
    colorizer_ir::journal::atomic_write(out_path.as_ref(), &payload)?;
    Ok(Sha256Digest::from_bytes(&payload))
}

pub fn sample_robust_swatch(img: &DynamicImage, rect: Rect) -> ColorizerResult<RobustSwatch> {
    let [x, y, w, h] = checked(rect, [img.width(), img.height()])?;
    let pixels = img.crop_imm(x, y, w, h).to_rgba16();
    let mut histograms = [vec![0u64; 65536], vec![0u64; 65536], vec![0u64; 65536]];
    let mut count = 0u64;
    for pixel in pixels.pixels() {
        if pixel.0[3] < 32768 {
            continue;
        }
        count += 1;
        for (hist, value) in histograms.iter_mut().zip(pixel.0) {
            hist[usize::from(value)] += 1;
        }
    }
    if count == 0 {
        return Err(ColorizerError::Validation(
            "reference crop contains no opaque samples".into(),
        ));
    }
    let trim = count / 10;
    let linear_rgb = histograms.map(|hist| {
        let mut seen = 0u64;
        let mut sum = 0.0;
        for (value, frequency) in hist.into_iter().enumerate().filter(|(_, n)| *n != 0) {
            let end = seen + frequency;
            let used = end.min(count - trim).saturating_sub(seen.max(trim));
            sum += f64::from(colorcore_rs::srgb_to_linear(value as f32 / 65535.)) * used as f64;
            seen = end;
        }
        (sum / (count - 2 * trim) as f64) as f32
    });
    Ok(RobustSwatch {
        srgb: linear_rgb.map(colorcore_rs::linear_to_srgb_u8),
        linear_rgb,
        oklab: colorcore_rs::linear_srgb_to_oklab(linear_rgb),
        sample_count: count,
    })
}

/// Measure differences in display-referred (8-bit sRGB) samples, excluding alpha below 50%.
pub fn measure_material(img: &DynamicImage) -> ColorizerResult<(RobustSwatch, [u8; 3])> {
    if u64::from(img.width()) * u64::from(img.height()) > 2 * 1024 * 1024 {
        return Err(ColorizerError::BudgetExhausted(
            "material patch pixels".into(),
        ));
    }
    let swatch = sample_robust_swatch(img, [0, 0, img.width(), img.height()])?;
    let pixels = img.to_rgba8();
    let mut luma_hist = [0u64; 256];
    let mut chroma_hist = [0u64; 256];
    let mut step_sum = 0u64;
    let mut neighbors = 0u64;
    let luma = |[r, g, b, _]: [u8; 4]| {
        ((54 * u32::from(r) + 183 * u32::from(g) + 19 * u32::from(b) + 128) / 256) as u8
    };
    for (x, y, pixel) in pixels.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        let light = luma(pixel.0);
        luma_hist[usize::from(light)] += 1;
        chroma_hist[usize::from(r.max(g).max(b) - r.min(g).min(b))] += 1;
        for (nx, ny) in [
            x.checked_sub(1).map(|v| (v, y)),
            y.checked_sub(1).map(|v| (x, v)),
        ]
        .into_iter()
        .flatten()
        {
            let neighbor = pixels.get_pixel(nx, ny);
            if neighbor[3] >= 128 {
                step_sum += u64::from(light.abs_diff(luma(neighbor.0)));
                neighbors += 1;
            }
        }
    }
    let range = |hist: [u64; 256]| {
        let count: u64 = hist.iter().sum();
        let percentile = |rank: u64| {
            let mut sum = 0;
            hist.iter()
                .position(|&n| {
                    sum += n;
                    sum > rank
                })
                .unwrap_or(255) as u8
        };
        percentile((count - 1) * 19 / 20) - percentile((count - 1) / 20)
    };
    Ok((
        swatch,
        [
            range(luma_hist),
            range(chroma_hist),
            ((step_sum + neighbors / 2) / neighbors.max(1)) as u8,
        ],
    ))
}

#[cfg(test)]
mod material_tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn alpha_and_spatial_structure_control_different_measurements() {
        let mut blocks = RgbaImage::from_pixel(9, 1, Rgba([0, 0, 0, 255]));
        let mut stripes = blocks.clone();
        for x in 0..8 {
            blocks.put_pixel(x, 0, Rgba([if x >= 4 { 255 } else { 0 }; 4]));
            stripes.put_pixel(x, 0, Rgba([if x % 2 == 1 { 255 } else { 0 }; 4]));
            blocks.get_pixel_mut(x, 0)[3] = 255;
            stripes.get_pixel_mut(x, 0)[3] = 255;
        }
        blocks.put_pixel(8, 0, Rgba([255, 0, 0, 127]));
        stripes.put_pixel(8, 0, Rgba([0, 255, 0, 127]));
        let (a, a_texture) = measure_material(&blocks.into()).unwrap();
        let (b, b_texture) = measure_material(&stripes.into()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.sample_count, 8);
        assert_eq!(a_texture, [255, 0, 36]);
        assert_eq!(b_texture, [255, 0, 255]);
        let transparent = DynamicImage::ImageRgba8(RgbaImage::new(1, 1));
        assert!(measure_material(&transparent).is_err());
    }
}
