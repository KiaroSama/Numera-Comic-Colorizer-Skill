//! Checks that must agree between source images, package QA and host originals.
use colorizer_ir::{ColorizerError, ColorizerResult, Sha256Digest};
use image::{DynamicImage, ImageFormat, ImageReader, metadata::Orientation};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

fn invalid(error: impl std::fmt::Display) -> ColorizerError {
    ColorizerError::Validation(format!("image decode: {error}"))
}

/// Header declarations needed by the still-image and PDF profile checks.
#[derive(Default)]
pub struct PngDeclarations {
    pub animated: bool,
    pub icc_count: usize,
    pub srgb: bool,
}

/// Inspect only chunk boundaries. The bounded pixel decoder validates the PNG.
/// In particular, never inflate profiles or text again to look for acTL.
pub fn png_declarations(bytes: &[u8]) -> ColorizerResult<PngDeclarations> {
    let malformed = || invalid("invalid PNG chunk header");
    let mut rest = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or_else(malformed)?;
    let mut result = PngDeclarations::default();
    loop {
        let (header, tail) = rest.split_first_chunk::<8>().ok_or_else(malformed)?;
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        rest = length
            .checked_add(4)
            .and_then(|end| tail.get(end..))
            .ok_or_else(malformed)?;
        match &header[4..] {
            b"IDAT" => return Ok(result),
            b"IEND" => return Err(malformed()),
            b"acTL" => result.animated = true,
            b"iCCP" => result.icc_count += 1,
            b"sRGB" => result.srgb = true,
            _ => {}
        }
    }
}

/// Inspect a dimension-checked raster before decoding its pixels.
/// TIFF stores display orientation in the first image directory.
pub fn inspect_still(bytes: &[u8], format: ImageFormat) -> ColorizerResult<Option<Orientation>> {
    let mut orientation = None;
    let multiple = match format {
        ImageFormat::Png => png_declarations(bytes)?.animated,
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
        ImageFormat::Jpeg => false,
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
    scan_header(bytes).map(|(split, _)| split)
}

fn scan_header(bytes: &[u8]) -> Option<(bool, Option<u8>)> {
    let mut adobe = None;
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
            0xc2 => return Some((false, adobe)),
            0xee if payload.starts_with(b"Adobe") && payload.len() >= 12 => {
                adobe = Some(payload[11]);
            }
            0xda => {
                let count = *payload.first()?;
                return Some((count < components?, adobe));
            }
            _ => {}
        }
        rest = next;
    }
}

/// Decode only sequential JPEGs whose first scan omits frame components.
/// Call after checking the original dimensions against the caller's pixel budget.
pub fn split_jpeg_pixels(
    bytes: &[u8],
    format: ImageFormat,
    size: (u32, u32),
) -> ColorizerResult<Option<DynamicImage>> {
    if format != ImageFormat::Jpeg
        || !separate_scans(bytes).ok_or_else(|| invalid("invalid JPEG scan header"))?
    {
        return Ok(None);
    }
    decode_separate_scans(bytes, size).map(Some)
}

fn decode_separate_scans(bytes: &[u8], size: (u32, u32)) -> ColorizerResult<DynamicImage> {
    let (format, mut data) = separate_samples(bytes, size, None)?;
    match format {
        jpeg_decoder::PixelFormat::RGB24 => {}
        jpeg_decoder::PixelFormat::CMYK32 => cmyk_to_rgb(&mut data),
        _ => return Err(invalid("unexpected separate-scan JPEG color format")),
    }
    image::RgbImage::from_raw(size.0, size.1, data)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| invalid("invalid JPEG dimensions"))
}

/// PDF stores the sample grid and color transform separately from EXIF.
/// Only return replacement bytes for sequential split scans. Never reduce a
/// four-component PDF image to three channels under its original dictionary.
pub fn split_pdf_jpeg(
    bytes: &[u8],
    size: (u32, u32),
    color_transform: Option<i64>,
) -> ColorizerResult<Option<Vec<u8>>> {
    let Some((true, adobe)) = scan_header(bytes) else {
        return Ok(None);
    };
    // PDF 1.7, Table 3.11. The Adobe marker takes precedence, and
    // three components default to YCbCr regardless of their identifiers.
    let transform = match adobe.map(i64::from).or(color_transform).unwrap_or(1) {
        0 => jpeg_decoder::ColorTransform::RGB,
        1 => jpeg_decoder::ColorTransform::YCbCr,
        _ => return Err(invalid("invalid PDF JPEG ColorTransform")),
    };
    let (_, samples) = separate_samples(bytes, size, Some(transform))?;
    Ok(Some(samples))
}

fn separate_samples(
    bytes: &[u8],
    size: (u32, u32),
    transform: Option<jpeg_decoder::ColorTransform>,
) -> ColorizerResult<(jpeg_decoder::PixelFormat, Vec<u8>)> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    if pixels == 0 || pixels > 32 << 20 {
        return Err(ColorizerError::BudgetExhausted("JPEG pixel limit".into()));
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.read_info().map_err(invalid)?;
    let info = decoder
        .info()
        .ok_or_else(|| invalid("missing JPEG frame"))?;
    if (u32::from(info.width), u32::from(info.height)) != size {
        return Err(invalid("JPEG decoders disagree on the image dimensions"));
    }
    let expected = pixels as usize * info.pixel_format.pixel_bytes();
    if let Some(transform) = transform {
        if info.pixel_format != jpeg_decoder::PixelFormat::RGB24 {
            return Err(invalid(
                "separate-scan PDF JPEG needs three components. Export an RGB PDF and retry.",
            ));
        }
        decoder.set_color_transform(transform);
    }
    decoder.set_max_decoding_buffer_size(expected);
    let data = decoder.decode().map_err(invalid)?;
    if data.len() != expected {
        return Err(invalid("unexpected JPEG sample count"));
    }
    Ok((info.pixel_format, data))
}

// jpeg-decoder returns non-inverted CMYK. Compact it to RGB in place.
fn cmyk_to_rgb(data: &mut Vec<u8>) {
    let pixels = data.len() / 4;
    for i in 0..pixels {
        let k = 255 - u16::from(data[4 * i + 3]);
        for channel in 0..3 {
            let ink = u16::from(data[4 * i + channel]);
            data[3 * i + channel] = ((255 - ink) * k / 255) as u8;
        }
    }
    data.truncate(3 * pixels);
}

pub(crate) fn png_bytes(path: &Path, limit: u64) -> ColorizerResult<Vec<u8>> {
    let mut file = File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > limit {
        return Err(ColorizerError::BudgetExhausted("PNG file size".into()));
    }
    let len = usize::try_from(info.len())
        .map_err(|_| ColorizerError::BudgetExhausted("PNG file size".into()))?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(ColorizerError::BudgetExhausted("PNG file size".into()));
    }
    Ok(bytes)
}

fn decode_png(bytes: &[u8], size: (u32, u32), max_alloc: u64) -> ColorizerResult<DynamicImage> {
    if u64::from(size.0) * u64::from(size.1) > 64 << 20 {
        return Err(ColorizerError::BudgetExhausted("PNG pixel limit".into()));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits);
    inspect_still(bytes, ImageFormat::Png)?;
    // ImageReader::decode applies limits to PNG metadata and reserves the pixel buffer.
    let image = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(limit)
            if limit.kind() == image::error::LimitErrorKind::InsufficientMemory =>
        {
            ColorizerError::BudgetExhausted("PNG decoder workspace".into())
        }
        other => invalid(other),
    })?;
    if (image.width(), image.height()) != size {
        return Err(invalid("PNG dimensions do not match the page"));
    }
    Ok(image)
}

/// Read, hash and decode one snapshot. Never reopen a checked path to obtain pixels.
pub fn verified_png(
    path: &Path,
    size: (u32, u32),
    expected: &Sha256Digest,
    max_bytes: u64,
) -> ColorizerResult<DynamicImage> {
    verified_png_with_buffer_limits(path, size, expected, max_bytes, 512 << 20)
}

/// Bound the encoded snapshot and the decoder's allocation allowance separately.
pub fn verified_png_with_buffer_limits(
    path: &Path,
    size: (u32, u32),
    expected: &Sha256Digest,
    max_bytes: u64,
    max_decode_bytes: u64,
) -> ColorizerResult<DynamicImage> {
    let bytes = png_bytes(path, max_bytes.min(colorizer_ir::Page::MAX_INPUT_BYTES))?;
    if Sha256Digest::from_bytes(&bytes) != *expected {
        return Err(ColorizerError::DigestMismatch("page PNG".into()));
    }
    decode_png(&bytes, size, max_decode_bytes.min(512 << 20))
}

/// Bound one encoded source plus the decoder's concurrent allocations.
pub fn verified_png_with_buffer_budget(
    path: &Path,
    size: (u32, u32),
    expected: &Sha256Digest,
    budget: u64,
) -> ColorizerResult<DynamicImage> {
    let encoded = path.metadata()?.len();
    let minimum_decoded = u64::from(size.0)
        .checked_mul(u64::from(size.1))
        .and_then(|pixels| pixels.checked_mul(8));
    let decode = budget
        .checked_sub(encoded)
        .filter(|&remaining| minimum_decoded.is_some_and(|minimum| minimum <= remaining))
        .ok_or_else(|| {
            ColorizerError::BudgetExhausted("PNG file size and decoded source buffers".into())
        })?;
    verified_png_with_buffer_limits(path, size, expected, encoded, decode)
}

pub(crate) fn mask_png(
    bytes: &[u8],
    size: (u32, u32),
    depth: u8,
    max_decode_bytes: u64,
) -> ColorizerResult<DynamicImage> {
    // Image decoders can expand palettes and sub-byte grayscale. Require native samples.
    if bytes.get(24..26) != Some(&[depth, 0]) {
        return Err(invalid(format!(
            "expected a native grayscale PNG{depth} mask"
        )));
    }
    decode_png(bytes, size, max_decode_bytes.min(256 << 20)).map_err(|error| match error {
        ColorizerError::UnsupportedInput(_) => invalid("masks require a still PNG image"),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_headers_do_not_bypass_the_decoded_byte_budget() {
        let mut png = Cursor::new(Vec::new());
        image::GrayImage::new(64, 64)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        assert!(bytes.len() < 4096);
        assert!(!png_declarations(&bytes).unwrap().animated);
        assert!(matches!(
            decode_png(&bytes, (64, 64), 4095),
            Err(ColorizerError::BudgetExhausted(_))
        ));
        assert!(decode_png(&bytes, (64, 64), 128 << 20).is_ok());
    }

    #[test]
    fn png_inspection_skips_payloads_and_rejects_truncated_headers() {
        let mut header = b"\x89PNG\r\n\x1a\n".to_vec();
        // An animation marker inside another chunk is just data. The real
        // decoder owns checksums and profiles, so this probe needs neither.
        header.extend_from_slice(b"\x00\x00\x00\x04iCCPacTL\x00\x00\x00\x00");
        header.extend_from_slice(b"\x00\x00\x00\x00IDAT\x00\x00\x00\x00");
        let chunks = png_declarations(&header).unwrap();
        assert!(!chunks.animated);
        assert_eq!(chunks.icc_count, 1);
        assert!(png_declarations(&header[..18]).is_err());
        header[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(png_declarations(&header).is_err());
        assert!(
            png_declarations(include_bytes!(
                "../../../tests/fixtures/rasters/animated.png"
            ))
            .unwrap()
            .animated
        );
    }

    #[test]
    fn cmyk_conversion_keeps_neighbors_and_black_levels() {
        let mut data = vec![0, 0, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 0, 0, 0, 128];
        cmyk_to_rgb(&mut data);
        assert_eq!(data, [255, 255, 255, 0, 255, 0, 0, 0, 0, 127, 127, 127]);
    }

    #[test]
    fn jpeg_fallback_rejects_a_mismatched_frame_or_missing_scan_data() {
        let bytes = include_bytes!("../../../tests/fixtures/rasters/split-green.jpg");
        assert!(decode_separate_scans(bytes, (15, 16)).is_err());
        assert!(decode_separate_scans(&bytes[..200], (16, 16)).is_err());
    }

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
