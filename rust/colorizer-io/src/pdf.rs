use crate::{archive::check_count, images::check_pixels, invalid};
use colorizer_ir::{ColorizerError, ColorizerResult, Page, PdfTransform};

pub(crate) struct PageGeometry {
    pub(crate) media_box: [f32; 4],
    pub(crate) rotation: i32,
    pub(crate) matrix: [f32; 6],
}

pub(crate) fn page_geometry(page: &Page) -> PageGeometry {
    // Standalone images use 72 DPI (one PDF point per pixel).
    let (media_box, rotation) = page.pdf_transform.as_ref().map_or(
        ([0.0, 0.0, page.width as f32, page.height as f32], 0),
        |t| (t.media_box, i32::from(t.rotation_deg % 360)),
    );
    let [x0, y0, x1, y1] = media_box;
    let (w, h) = (x1 - x0, y1 - y0);
    // Hayro already applied /Rotate. Undo that rotation in user space before the PDF viewer applies it again.
    let matrix = match rotation {
        90 => [0.0, h, -w, 0.0, x1, y0],
        180 => [-w, 0.0, 0.0, -h, x1, y1],
        270 => [0.0, -h, w, 0.0, x0, y1],
        _ => [w, 0.0, 0.0, h, x0, y0],
    };
    PageGeometry {
        media_box,
        rotation,
        matrix,
    }
}
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{Pdf, page::Rotation},
};
use image::{DynamicImage, RgbaImage};
use lopdf::{Document, LoadOptions};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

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
    for id in &pages {
        doc.get_page_content_with_limit(*id, 16 << 20)
            .map_err(|e| invalid(format!("PDF page content: {e}")))?;
    }
    for object in doc.objects.values() {
        if let Ok(stream) = object.as_stream()
            && stream
                .dict
                .get(b"Subtype")
                .and_then(lopdf::Object::as_name)
                .ok()
                == Some(b"Image")
        {
            let number = |k: &[u8]| -> ColorizerResult<u32> {
                u32::try_from(
                    stream
                        .dict
                        .get(k)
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
    drop(doc);
    let pdf = Pdf::new(bytes).map_err(|e| invalid(format!("PDF renderer parse: {e:?}")))?;
    if pdf.pages().len() != pages.len() {
        return Err(invalid("PDF parsers disagree on page count"));
    }
    let scale = dpi / 72.0;
    let warning = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&warning);
    let interpret = InterpreterSettings {
        warning_sink: Arc::new(move |_| signal.store(true, Ordering::Relaxed)),
        ..InterpreterSettings::default()
    };
    let settings = RenderSettings::default();
    let dimensions = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        ..PixmapSettings::default()
    };
    for (i, page) in pdf.pages().iter().enumerate() {
        let (width, height) = page.render_dimensions();
        let (w, h) = (width * scale, height * scale);
        if !(1.0..=f32::from(u16::MAX)).contains(&w) || !(1.0..=f32::from(u16::MAX)).contains(&h) {
            return Err(ColorizerError::BudgetExhausted(
                "PDF raster dimensions".into(),
            ));
        }
        check_pixels(w as u32, h as u32, max_pixels)?;
        let box_ = page.media_box();
        let media_box = [
            box_.x0 as f32,
            box_.y0 as f32,
            box_.x1 as f32,
            box_.y1 as f32,
        ];
        if media_box.iter().any(|value| !value.is_finite())
            || media_box[0] >= media_box[2]
            || media_box[1] >= media_box[3]
        {
            return Err(invalid("PDF media box is invalid"));
        }
        let rotation_deg = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        };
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
        page_ready(
            i,
            image.into(),
            PdfTransform {
                dpi,
                media_box,
                rotation_deg,
                scale_x: scale,
                scale_y: scale,
            },
        )?;
    }
    Ok(())
}
