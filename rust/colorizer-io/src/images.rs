use crate::invalid;
use colorizer_ir::{ColorizerError, ColorizerResult, PageClassification};
use image::{
    ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, metadata::Orientation,
};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

pub(crate) const MAX_INPUT: u64 = 512 << 20;
pub(crate) const MAX_PAGE_BYTES: u64 = 128 << 20;
pub(crate) const MAX_PIXELS: u64 = 32 * 1024 * 1024;

pub(crate) struct Decoded {
    pub image: DynamicImage,
    pub orientation: Option<u8>,
    pub icc_policy: &'static str,
}

pub(crate) fn read_limited(reader: impl Read, max: u64) -> ColorizerResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(ColorizerError::BudgetExhausted("input byte limit".into()));
    }
    Ok(bytes)
}

pub(crate) fn read_file(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > max {
        return Err(ColorizerError::BudgetExhausted(
            "file size or type is outside input limits".into(),
        ));
    }
    read_limited(file, max)
}

pub(crate) fn check_pixels(width: u32, height: u32, max: u64) -> ColorizerResult<()> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > max.min(MAX_PIXELS) {
        return Err(ColorizerError::BudgetExhausted(format!(
            "page dimensions {width}x{height} exceed the pixel budget"
        )));
    }
    Ok(())
}

pub(crate) fn depth(image: &DynamicImage) -> u8 {
    let color = image.color();
    color.bytes_per_pixel() / color.channel_count() * 8
}

pub(crate) enum EntryKind {
    Page,
    Metadata,
    Unsupported,
}

pub(crate) fn entry_kind(name: &str) -> EntryKind {
    let mut parts = name.rsplit('/');
    let file = parts.next().unwrap_or(name).to_ascii_lowercase();
    if file.starts_with('.')
        || matches!(file.as_str(), "thumbs.db" | "desktop.ini" | "mimetype")
        || parts.any(|dir| {
            dir.starts_with('.')
                || dir.eq_ignore_ascii_case("__MACOSX")
                || dir.eq_ignore_ascii_case("META-INF")
        })
    {
        return EntryKind::Metadata;
    }
    match Path::new(&file).extension().and_then(|ext| ext.to_str()) {
        Some("png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff") => EntryKind::Page,
        Some("txt" | "json" | "xml" | "nfo" | "md" | "ini" | "sfv" | "url") => EntryKind::Metadata,
        _ => EntryKind::Unsupported,
    }
}

fn image_error(error: image::ImageError) -> ColorizerError {
    invalid(format!("image decode: {error}"))
}

fn open_decoder(bytes: &[u8], max: u64) -> ColorizerResult<(ImageFormat, impl ImageDecoder + '_)> {
    let fmt = image::guess_format(bytes).map_err(|e| invalid(format!("image format: {e}")))?;
    if !matches!(
        fmt,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Tiff
    ) {
        return Err(ColorizerError::UnsupportedInput(
            "expected a still PNG, JPEG, WebP, or TIFF image".into(),
        ));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = Limits::default();
    limits.max_alloc = Some((max.min(MAX_PIXELS) * 16).min(MAX_INPUT));
    limits.max_image_width = Some(max.min(MAX_PIXELS) as u32);
    limits.max_image_height = limits.max_image_width;
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(image_error)?;
    let (w, h) = decoder.dimensions();
    check_pixels(w, h, max)?;
    Ok((fmt, decoder))
}

pub(crate) fn decode(bytes: &[u8], max: u64) -> ColorizerResult<Decoded> {
    let (fmt, mut decoder) = open_decoder(bytes, max)?;
    let mut orientation = None;
    let animated = match fmt {
        ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .map_err(image_error)?
            .is_apng()
            .map_err(image_error)?,
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
            .map_err(image_error)?
            .has_animation(),
        ImageFormat::Tiff => {
            let bad = |e| invalid(format!("TIFF decode: {e}"));
            let mut tiff = tiff::decoder::Decoder::new(Cursor::new(bytes)).map_err(bad)?;
            // TIFF stores Orientation directly in its image directory.
            orientation = tiff
                .find_tag_unsigned::<u16>(tiff::tags::Tag::Orientation)
                .map_err(bad)?
                .and_then(|tag| u8::try_from(tag).ok())
                .and_then(Orientation::from_exif);
            tiff.more_images()
        }
        _ => false,
    };
    if animated {
        return Err(ColorizerError::UnsupportedInput(
            "animated or multi-image input".into(),
        ));
    }
    if fmt != ImageFormat::Tiff {
        orientation = decoder
            .exif_metadata()
            .map_err(image_error)?
            .as_deref()
            .and_then(Orientation::from_exif_chunk);
    }
    let icc_policy = if decoder.icc_profile().map_err(image_error)?.is_some() {
        "embedded_profile_not_applied"
    } else {
        "assume_srgb"
    };
    let mut image = DynamicImage::from_decoder(decoder).map_err(image_error)?;
    if let Some(value) = orientation {
        image.apply_orientation(value);
    }
    if !matches!(depth(&image), 8 | 16) {
        return Err(ColorizerError::UnsupportedInput(
            "unsupported sample depth".into(),
        ));
    }
    Ok(Decoded {
        image,
        orientation: orientation.map(Orientation::to_exif),
        icc_policy,
    })
}

// The PNG decoder tolerates unreadable iCCP chunks. Check their declarations
// so that PDF export can distinguish broken or ambiguous metadata from no ICC.
fn png_profile_chunks(mut bytes: &[u8]) -> (usize, bool) {
    bytes = &bytes[8..];
    let (mut profiles, mut srgb) = (0, false);
    while let Some((header, data)) = bytes.split_first_chunk::<8>() {
        let kind = &header[4..];
        if matches!(kind, b"IDAT" | b"IEND") {
            break;
        }
        profiles += usize::from(kind == b"iCCP");
        srgb |= kind == b"sRGB";
        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let Some(next) = size.checked_add(4).and_then(|end| data.get(end..)) else {
            break;
        };
        bytes = next;
    }
    (profiles, srgb)
}

fn valid_icc_tag_table(profile: &[u8]) -> bool {
    let Some((count, payload)) = profile
        .get(128..)
        .and_then(|bytes| bytes.split_first_chunk::<4>())
    else {
        return false;
    };
    let count = u32::from_be_bytes(*count) as usize;
    let Some(table_size) = count.checked_mul(12) else {
        return false;
    };
    let Some(table) = payload.get(..table_size) else {
        return false;
    };
    let table_end = 132 + table_size;
    let (entries, _) = table.as_chunks::<12>();
    count != 0
        && entries.iter().all(|entry| {
            let offset = u32::from_be_bytes([entry[4], entry[5], entry[6], entry[7]]) as usize;
            let size = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            offset >= table_end
                && offset.is_multiple_of(4)
                && size >= 8
                && offset
                    .checked_add(size)
                    .is_some_and(|end| end <= profile.len())
        })
}

pub(crate) fn embedded_rgb_icc(bytes: &[u8]) -> ColorizerResult<Option<Vec<u8>>> {
    let (format, mut decoder) = open_decoder(bytes, MAX_PIXELS)?;
    let profile = decoder.icc_profile().map_err(image_error)?;
    if format == ImageFormat::Png {
        let (profiles, srgb) = png_profile_chunks(bytes);
        if profiles > 1 || (profiles == 1 && (srgb || profile.is_none())) {
            return Err(invalid("malformed or conflicting PNG ICC color metadata"));
        }
    }
    let Some(profile) = profile else {
        return Ok(None);
    };
    if !matches!(
        decoder.color_type(),
        ColorType::Rgb8 | ColorType::Rgba8 | ColorType::Rgb16 | ColorType::Rgba16
    ) || profile.len() < 132
        || u32::from_be_bytes([profile[0], profile[1], profile[2], profile[3]]) as usize
            != profile.len()
        || &profile[36..40] != b"acsp"
        || &profile[16..20] != b"RGB "
        || !matches!(&profile[20..24], b"XYZ " | b"Lab ")
        || !matches!(&profile[12..16], b"scnr" | b"mntr" | b"prtr" | b"spac")
    {
        return Err(invalid(
            "embedded ICC profile is incompatible with PDF RGB samples",
        ));
    }
    if !valid_icc_tag_table(&profile) {
        return Err(invalid("malformed ICC tag table"));
    }
    Ok(Some(profile))
}

pub(crate) fn write_png(image: &DynamicImage, path: &Path) -> ColorizerResult<()> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    image
        .write_to(&mut file, ImageFormat::Png)
        .map_err(|e| invalid(format!("PNG encode: {e}")))?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn classify(image: &DynamicImage) -> (PageClassification, f32) {
    let rgb = image.to_rgba16();
    let (mut colored, mut visible) = (0u32, 0u32);
    for p in rgb.pixels() {
        let [r, g, b, a] = p.0;
        if a == 0 {
            continue;
        }
        visible += 1;
        if r.max(g).max(b) - r.min(g).min(b) > 1028 {
            colored += 1;
        }
    }
    let ratio = if visible == 0 {
        0.0
    } else {
        colored as f32 / visible as f32
    };
    let class = match ratio {
        0.0 => PageClassification::Monochrome,
        x if x < 0.02 => PageClassification::SpotColor,
        x if x < 0.20 => PageClassification::Mixed,
        _ => PageClassification::Colored,
    };
    (class, ratio)
}

/// Decode a still reference from bytes with the same limits and orientation rules as pages.
pub fn decode_character_image(bytes: &[u8]) -> ColorizerResult<DynamicImage> {
    Ok(decode(bytes, 16 * 1024 * 1024)?.image)
}

/// Read a still reference using the same orientation, codec and allocation rules as pages.
pub fn read_character_image(
    path: &Path,
) -> ColorizerResult<(DynamicImage, colorizer_ir::Sha256Digest)> {
    let bytes = read_file(path, 32 << 20)?;
    let digest = colorizer_ir::Sha256Digest::from_bytes(&bytes);
    Ok((decode_character_image(&bytes)?, digest))
}
