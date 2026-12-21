mod jpeg;
mod resources;

use crate::{
    archive::check_count,
    images::{MAX_INPUT, check_pixels, read_file},
    invalid,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, PDF_GEOMETRY_VERSION, Page, PdfTransform, Project,
    Sha256Digest, WorkRoot, verify_originals_immutable,
};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{Pdf, page::Rotation},
};
use image::{DynamicImage, RgbaImage};
use lopdf::{Dictionary, Document, LoadOptions, Object};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn legacy_original_error(page: &Page, error: impl std::fmt::Display) -> ColorizerError {
    invalid(format!(
        "legacy PDF geometry cannot be verified for {}: the retained original PDF is missing or unreadable ({error}); reimport the source PDF",
        page.page_id
    ))
}

fn read_legacy_original(root: &WorkRoot, page: &Page) -> ColorizerResult<Vec<u8>> {
    root.resolve(&page.original_relpath)
        .and_then(|path| read_file(&path, MAX_INPUT))
        .map_err(|error| legacy_original_error(page, error))
}

pub(crate) fn verify_pdf_originals(root: &WorkRoot, project: &Project) -> ColorizerResult<()> {
    let Err(error) = verify_originals_immutable(root, project) else {
        return Ok(());
    };
    // Give legacy sources reimport guidance without accepting an original that failed its check.
    let missing = match &error {
        ColorizerError::MissingArtifact(path) => Some(path.as_str()),
        ColorizerError::Io(_) | ColorizerError::InvalidPath(_) => None,
        _ => return Err(error),
    };
    for page in &project.pages {
        if missing.is_none_or(|path| path == page.original_relpath.as_str())
            && page
                .pdf_transform
                .as_ref()
                .is_some_and(|pdf| pdf.geometry_version < PDF_GEOMETRY_VERSION)
        {
            drop(read_legacy_original(root, page)?);
        }
    }
    Err(error)
}

fn legacy_box_matches(actual: [f32; 4], saved: [f32; 4]) -> bool {
    actual
        .into_iter()
        .zip(saved)
        .all(|(actual, saved)| (actual - saved).abs() <= 1e-3)
}

fn check_legacy_transform(
    doc: &Document,
    ids: &[lopdf::ObjectId],
    digest: &Sha256Digest,
    page: &Page,
    transform: &PdfTransform,
) -> ColorizerResult<()> {
    if digest != &page.original_sha256 {
        return Err(ColorizerError::DigestMismatch(
            page.original_relpath.to_string(),
        ));
    }
    let id = ids.get(page.source_order).copied().ok_or_else(|| {
        invalid(format!(
            "legacy PDF geometry mismatch for {}: the page is absent from the retained original PDF; reimport the source PDF",
            page.page_id
        ))
    })?;
    let original_page = doc
        .get_dictionary(id)
        .map_err(|error| legacy_original_error(page, error))?;
    let original = read_transform(doc, original_page, transform.dpi)
        .map_err(|error| legacy_original_error(page, error))?;
    let crop_matches = match (original.crop_box, transform.crop_box) {
        (None, None) => true,
        (Some(actual), Some(saved)) => legacy_box_matches(actual, saved),
        (Some(_), None) => {
            return Err(invalid(format!(
                "legacy PDF page {} did not record the original /CropBox: export and verification refuse to stretch its raster because its masks and review hashes use legacy geometry; reimport the source PDF",
                page.page_id
            )));
        }
        (None, Some(_)) => false,
    };
    if !crop_matches
        || original.rotation_deg != transform.rotation_deg
        || !legacy_box_matches(original.media_box, transform.media_box)
    {
        return Err(invalid(format!(
            "legacy PDF geometry mismatch for {}: saved geometry differs from the retained original PDF; reimport the source PDF",
            page.page_id
        )));
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    pub(crate) static LEGACY_PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn export_transforms(
    root: &WorkRoot,
    project: &Project,
) -> ColorizerResult<Vec<PdfTransform>> {
    // Standalone images use 72 DPI (one PDF point per pixel).
    let mut legacy = std::collections::BTreeMap::<_, Vec<_>>::new();
    let transforms = project
        .pages
        .iter()
        .map(|page| {
            if let Some(transform) = &page.pdf_transform {
                if transform.geometry_version < PDF_GEOMETRY_VERSION {
                    legacy
                        .entry(&page.original_relpath)
                        .or_default()
                        .push((page, transform));
                }
                transform.clone()
            } else {
                PdfTransform {
                    geometry_version: PDF_GEOMETRY_VERSION,
                    dpi: 72.0,
                    media_box: [0.0, 0.0, page.width as f32, page.height as f32],
                    crop_box: None,
                    rotation_deg: 0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                }
            }
        })
        .collect();
    // Parse each retained original once and release it before processing the next one.
    for pages in legacy.values() {
        let first = pages[0].0;
        let bytes = read_legacy_original(root, first)?;
        let digest = Sha256Digest::from_bytes(&bytes);
        if digest != first.original_sha256 {
            return Err(ColorizerError::DigestMismatch(
                first.original_relpath.to_string(),
            ));
        }
        let doc = inspect(&bytes).map_err(|e| legacy_original_error(first, e))?;
        #[cfg(test)]
        LEGACY_PARSE_COUNT.with(|count| count.set(count.get() + 1));
        let ids = doc
            .page_iter()
            .take(crate::archive::MAX_PAGES + 1)
            .collect::<Vec<_>>();
        check_count(ids.len())?;
        for &(page, transform) in pages {
            check_legacy_transform(&doc, &ids, &digest, page, transform)?;
        }
    }
    Ok(transforms)
}

pub(crate) fn inspect(bytes: &[u8]) -> ColorizerResult<Document> {
    let pdf = Document::load_mem_with_options(
        bytes,
        LoadOptions {
            strict: true,
            ..LoadOptions::with_max_decompressed_size(256 << 20)
        },
    )
    .map_err(|e| invalid(format!("PDF parse: {e}")))?;
    if pdf.is_encrypted() || pdf.was_encrypted() || pdf.trailer.has(b"Encrypt") {
        return Err(ColorizerError::UnsupportedInput("encrypted PDF".into()));
    }
    Ok(pdf)
}

fn inherited<'a>(
    doc: &'a Document,
    mut page: &'a Dictionary,
    key: &[u8],
) -> ColorizerResult<Option<&'a Object>> {
    let bad = |e| invalid(format!("PDF page geometry: {e}"));
    for _ in 0..64 {
        if page.has(key) {
            let value = page.get_deref(key, doc).map_err(bad)?;
            if !matches!(value, Object::Null) {
                return Ok(Some(value));
            }
        }
        if !page.has(b"Parent") {
            return Ok(None);
        }
        page = page
            .get_deref(b"Parent", doc)
            .and_then(Object::as_dict)
            .map_err(bad)?;
    }
    Err(invalid("PDF page parent chain exceeds depth limit"))
}

fn rectangle(doc: &Document, value: &Object) -> ColorizerResult<[f32; 4]> {
    let bad = |_| invalid("invalid PDF page rectangle");
    let values = value.as_array().map_err(bad)?;
    let mut rect = [0.0; 4];
    if values.len() != rect.len() {
        return Err(invalid("PDF page rectangle must contain four coordinates"));
    }
    for (out, node) in rect.iter_mut().zip(values) {
        *out = doc
            .dereference(node)
            .and_then(|(_, n)| n.as_float())
            .map_err(bad)?;
    }
    if !rect.into_iter().all(f32::is_finite) {
        return Err(invalid("PDF page rectangle has non-finite coordinates"));
    }
    let [x0, y0, x1, y1] = rect;
    Ok([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
}

fn user_unit(doc: &Document, page: &Dictionary) -> ColorizerResult<f32> {
    // UserUnit is a page entry, not an inheritable page-tree attribute.
    let unit = if page.has(b"UserUnit") {
        match page
            .get_deref(b"UserUnit", doc)
            .map_err(|_| invalid("invalid PDF /UserUnit"))?
        {
            Object::Null => 1.0,
            value => value
                .as_float()
                .map_err(|_| invalid("invalid PDF /UserUnit"))?,
        }
    } else {
        1.0
    };
    if !unit.is_finite() || unit <= 0.0 {
        return Err(invalid("PDF /UserUnit must be a finite positive number"));
    }
    Ok(unit)
}

pub(crate) fn read_transform(
    doc: &Document,
    page: &Dictionary,
    dpi: f32,
) -> ColorizerResult<PdfTransform> {
    let unit = user_unit(doc, page)?;
    let media_box = inherited(doc, page, b"MediaBox")?
        .ok_or_else(|| invalid("missing PDF media box"))
        .and_then(|v| rectangle(doc, v))?
        .map(|v| v * unit);
    let crop_box = inherited(doc, page, b"CropBox")?
        .map(|v| rectangle(doc, v))
        .transpose()?
        .map(|rect| rect.map(|v| v * unit));
    if !media_box.into_iter().all(f32::is_finite)
        || crop_box.is_some_and(|rect| !rect.into_iter().all(f32::is_finite))
    {
        return Err(invalid("PDF /UserUnit produces non-finite page geometry"));
    }
    let rotation_deg = inherited(doc, page, b"Rotate")?
        .map_or(Ok(0), Object::as_i64)
        .map_err(|_| invalid("invalid PDF page rotation"))?
        .rem_euclid(360) as u16;
    if !matches!(rotation_deg, 0 | 90 | 180 | 270) {
        return Err(invalid("invalid PDF page rotation"));
    }
    let mut transform = PdfTransform {
        geometry_version: PDF_GEOMETRY_VERSION,
        dpi,
        media_box,
        crop_box,
        rotation_deg,
        scale_x: dpi / 72.0,
        scale_y: dpi / 72.0,
    };
    let (w, h) = transform.effective_display_size_pt();
    if ![w, h].into_iter().all(|n| n.is_finite() && n > 0.0) {
        return Err(invalid("PDF effective crop box has invalid dimensions"));
    }
    transform.crop_box = crop_box.map(|_| transform.effective_box());
    Ok(transform)
}

pub(crate) fn rasterize(
    bytes: Vec<u8>,
    dpi: f32,
    max_pixels: u64,
    mut page_ready: impl FnMut(usize, DynamicImage, PdfTransform) -> ColorizerResult<()>,
) -> ColorizerResult<()> {
    let doc = inspect(&bytes)?;
    let pages = doc
        .page_iter()
        .take(crate::archive::MAX_PAGES + 1)
        .collect::<Vec<_>>();
    check_count(pages.len())?;
    let transforms = pages
        .iter()
        .map(|&id| {
            let page = doc
                .get_dictionary(id)
                .map_err(|e| invalid(format!("PDF page: {e}")))?;
            Ok((read_transform(&doc, page, dpi)?, user_unit(&doc, page)?))
        })
        .collect::<ColorizerResult<Vec<_>>>()?;
    for object in doc.objects.values() {
        if let Ok(stream) = object.as_stream()
            && stream.dict.has(b"Subtype")
        {
            let subtype = stream
                .dict
                .get_deref(b"Subtype", &doc)
                .and_then(Object::as_name)
                .map_err(|_| invalid("PDF stream has invalid subtype"))?;
            if subtype != b"Image" {
                continue;
            }
            let number = |k: &[u8]| -> ColorizerResult<u32> {
                u32::try_from(
                    stream
                        .dict
                        .get_deref(k, &doc)
                        .and_then(lopdf::Object::as_i64)
                        .map_err(|_| invalid("PDF image has invalid dimensions"))?,
                )
                .map_err(|_| invalid("PDF image has invalid dimensions"))
            };
            check_pixels(
                number(b"Width")?,
                number(b"Height")?,
                crate::images::MAX_PIXELS,
            )?;
        }
    }
    let bytes = jpeg::render_copy(bytes, doc, &pages)?;
    let pdf = Pdf::new(bytes).map_err(|e| invalid(format!("PDF renderer parse: {e:?}")))?;
    if pdf.pages().len() != pages.len() {
        return Err(invalid("PDF parsers disagree on page count"));
    }
    let warning = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&warning);
    let interpret = InterpreterSettings {
        warning_sink: Arc::new(move |_| signal.store(true, Ordering::Relaxed)),
        ..InterpreterSettings::default()
    };
    let settings = RenderSettings::default();
    for (i, (page, (mut transform, unit))) in pdf.pages().iter().zip(transforms).enumerate() {
        // Hayro reports raw user-space coordinates; normalize its raster scale per page.
        let scale = dpi / 72.0 * unit;
        let dimensions = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            ..PixmapSettings::default()
        };
        let visible = page.intersected_crop_box();
        let rendered_box =
            [visible.x0, visible.y0, visible.x1, visible.y1].map(|n| n as f32 * unit);
        let rotation = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        };
        if rendered_box != transform.effective_box() || rotation != transform.rotation_deg {
            return Err(invalid("PDF parsers disagree on visible page geometry"));
        }
        let (width, height) = page.render_dimensions();
        let (w, h) = (width * scale, height * scale);
        if !(1.0..=f32::from(u16::MAX)).contains(&w) || !(1.0..=f32::from(u16::MAX)).contains(&h) {
            return Err(ColorizerError::BudgetExhausted(
                "PDF raster dimensions".into(),
            ));
        }
        let (w, h) = (w as u32, h as u32);
        check_pixels(w, h, max_pixels)?;
        let (width_pt, height_pt) = transform.effective_display_size_pt();
        transform.scale_x = w as f32 / width_pt;
        transform.scale_y = h as f32 / height_pt;
        let pix = hayro::render(
            page,
            &RenderCache::new(),
            &interpret,
            &settings,
            &dimensions,
        );
        if warning.load(Ordering::Relaxed) {
            return Err(invalid(format!(
                "PDF renderer could not preserve page {}",
                i + 1
            )));
        }
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        for pixel in pix.data() {
            let [r, g, b, a] = [pixel.r, pixel.g, pixel.b, pixel.a];
            let channel = |c| {
                if a == 0 {
                    0
                } else {
                    ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
            };
            rgba.extend([channel(r), channel(g), channel(b), a]);
        }
        let image = RgbaImage::from_raw(u32::from(pix.width()), u32::from(pix.height()), rgba)
            .ok_or_else(|| invalid("PDF raster length mismatch"))?;
        page_ready(i, image.into(), transform)?;
    }
    Ok(())
}
