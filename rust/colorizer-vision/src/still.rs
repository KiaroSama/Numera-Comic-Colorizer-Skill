//! Checks that must agree between source images, package QA and host originals.
use colorizer_ir::{ColorizerError, ColorizerResult, Sha256Digest};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

fn invalid(error: impl std::fmt::Display) -> ColorizerError {
    ColorizerError::Validation(format!("image decode: {error}"))
}

/// Inspect a dimension-checked raster before decoding its pixels.
/// TIFF stores display orientation in the first image directory.
pub fn inspect_still(bytes: &[u8], format: ImageFormat) -> ColorizerResult<Option<Orientation>> {
    let mut orientation = None;
    let multiple = match format {
        ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .map_err(invalid)?
            .is_apng()
            .map_err(invalid)?,
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
            .map_err(invalid)?
            .has_animation(),
        ImageFormat::Tiff => {
            let mut tiff = tiff::decoder::Decoder::new(Cursor::new(bytes)).map_err(invalid)?;
            orientation = tiff
                .find_tag_unsigned::<u16>(tiff::tags::Tag::Orientation)
                .map_err(invalid)?
                .and_then(|tag| u8::try_from(tag).ok())
                .and_then(Orientation::from_exif);
            tiff.more_images()
        }
        ImageFormat::Jpeg => {
            if separate_scans(bytes).ok_or_else(|| invalid("invalid JPEG scan header"))? {
                return Err(ColorizerError::UnsupportedInput(
                    "sequential JPEG with separate scans can decode with incorrect colors. Convert the original to PNG with a trusted decoder and retry".into(),
                ));
            }
            false
        }
        _ => {
            return Err(ColorizerError::UnsupportedInput(
                "expected a still PNG, JPEG, WebP, or TIFF image".into(),
            ));
        }
    };
    if multiple {
        return Err(ColorizerError::UnsupportedInput(
            "animated or multi-image input".into(),
        ));
    }
    Ok(orientation)
}

// zune-jpeg 0.5.15 can change colors without returning an error (upstream #496).
// Compare component counts only for sequential DCT. Progressive scans normally
// contain a subset. Skip entire length-delimited payloads, including thumbnails.
fn separate_scans(bytes: &[u8]) -> Option<bool> {
    let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
    let mut components = None;
    loop {
        rest = rest.strip_prefix(&[0xff])?;
        while let Some(next) = rest.strip_prefix(&[0xff]) {
            rest = next;
        }
        let (&marker, tail) = rest.split_first()?;
        if marker == 0x01 {
            rest = tail;
            continue;
        }
        let (length, _) = tail.split_first_chunk::<2>()?;
        let (segment, next) = tail.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
        let payload = segment.get(2..)?;
        match marker {
            0xc0 | 0xc1 => components = Some(*payload.get(5)?),
            0xc2 => return Some(false),
            0xda => {
                let count = *payload.first()?;
                return Some(count < components?);
            }
            _ => {}
        }
        rest = next;
    }
}

fn png_bytes(path: &Path, limit: u64) -> ColorizerResult<Vec<u8>> {
    let file = File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > limit {
        return Err(ColorizerError::BudgetExhausted("PNG file size".into()));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ColorizerError::BudgetExhausted("PNG file size".into()));
    }
    Ok(bytes)
}

fn decode_png(bytes: &[u8], size: (u32, u32)) -> ColorizerResult<DynamicImage> {
    if u64::from(size.0) * u64::from(size.1) > 64 << 20 {
        return Err(ColorizerError::BudgetExhausted("PNG pixel limit".into()));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(invalid)?;
    if decoder.dimensions() != size {
        return Err(invalid("PNG dimensions do not match the page"));
    }
    inspect_still(bytes, ImageFormat::Png)?;
    DynamicImage::from_decoder(decoder).map_err(invalid)
}

/// Read, hash and decode one snapshot. Never reopen a checked path to obtain pixels.
pub fn verified_png(
    path: &Path,
    size: (u32, u32),
    expected: &Sha256Digest,
    max_bytes: u64,
) -> ColorizerResult<DynamicImage> {
    let bytes = png_bytes(path, max_bytes.min(512 << 20))?;
    if Sha256Digest::from_bytes(&bytes) != *expected {
        return Err(ColorizerError::DigestMismatch("page PNG".into()));
    }
    decode_png(&bytes, size)
}

pub(crate) fn mask_png(path: &Path, size: (u32, u32), depth: u8) -> ColorizerResult<DynamicImage> {
    let bytes = png_bytes(path, 256 << 20)?;
    // Image decoders can expand palettes and sub-byte grayscale. Require native samples.
    if bytes.get(24..26) != Some(&[depth, 0]) {
        return Err(invalid(
            "expected a native grayscale mask with the required bit depth",
        ));
    }
    decode_png(&bytes, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_scan_check_skips_marker_fill_and_embedded_thumbnails() {
        // A marker-like byte sequence inside APP1 must never be read as the scan.
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1, 0, 7, 0xff, 0xda, 0, 3, 1];
        bytes.extend([0xff, 0xff, 0xc0, 0, 8, 8, 0, 16, 0, 16, 3]);
        bytes.extend([0xff, 0xda, 0, 3, 3]);
        assert_eq!(separate_scans(&bytes), Some(false));
        for length in 0..bytes.len() {
            assert_eq!(separate_scans(&bytes[..length]), None);
        }
        *bytes.last_mut().unwrap() = 1;
        assert_eq!(separate_scans(&bytes), Some(true));
        bytes[13] = 0xc1;
        assert_eq!(separate_scans(&bytes), Some(true));
        bytes[21] = 1;
        assert_eq!(separate_scans(&bytes), Some(false));
        bytes[21] = 3;
        bytes[13] = 0xc2;
        assert_eq!(separate_scans(&bytes), Some(false));
    }
}
