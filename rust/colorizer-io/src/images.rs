use crate::invalid;
use colorizer_ir::{ColorizerError, ColorizerResult, PageClassification};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, metadata::Orientation};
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

pub(crate) fn decode(bytes: &[u8], max: u64) -> ColorizerResult<Decoded> {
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
    let bad = |e: image::ImageError| invalid(format!("image decode: {e}"));
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let (w, h) = decoder.dimensions();
    check_pixels(w, h, max)?;
    let animated = match fmt {
        ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .map_err(bad)?
            .is_apng()
            .map_err(bad)?,
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
            .map_err(bad)?
            .has_animation(),
        ImageFormat::Tiff => tiff::decoder::Decoder::new(Cursor::new(bytes))
            .map_err(|e| invalid(format!("TIFF decode: {e}")))?
            .more_images(),
        _ => false,
    };
    if animated {
        return Err(ColorizerError::UnsupportedInput(
            "animated or multi-image input".into(),
        ));
    }
    let orientation = decoder
        .exif_metadata()
        .map_err(bad)?
        .as_deref()
        .and_then(Orientation::from_exif_chunk);
    let icc_policy = if decoder.icc_profile().map_err(bad)?.is_some() {
        "embedded_profile_not_applied"
    } else {
        "assume_srgb"
    };
    let mut image = DynamicImage::from_decoder(decoder).map_err(bad)?;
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

/// Read a still reference using the same orientation, codec and allocation rules as pages.
pub fn read_character_image(
    path: &Path,
) -> ColorizerResult<(DynamicImage, colorizer_ir::Sha256Digest)> {
    let bytes = read_file(path, 32 << 20)?;
    let digest = colorizer_ir::Sha256Digest::from_bytes(&bytes);
    Ok((decode(&bytes, 16 * 1024 * 1024)?.image, digest))
}
