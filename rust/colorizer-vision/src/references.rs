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

pub fn extract_reference_crop(
    img: &DynamicImage,
    rect: Rect,
    out_path: impl AsRef<Path>,
) -> ColorizerResult<Sha256Digest> {
    let [x, y, w, h] = checked(rect, [img.width(), img.height()])?;
    let mut bytes = Cursor::new(Vec::new());
    img.crop_imm(x, y, w, h)
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|e| ColorizerError::Validation(e.to_string()))?;
    let payload = bytes.into_inner();
    std::fs::write(out_path, &payload)?;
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
