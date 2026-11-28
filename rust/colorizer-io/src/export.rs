use crate::{
    images::{self, MAX_PAGE_BYTES, MAX_PIXELS, read_file},
    invalid,
    package::{PackageReport, verify_at},
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageClassification, Project, RelativeWorkPath,
    Sha256Digest, WorkRoot,
};
use flate2::{Compression, write::ZlibEncoder};
use image::{DynamicImage, ImageFormat};
use pdf_writer::{Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ExportFormat {
    PngDir,
    Cbz,
    Pdf,
}

#[derive(Clone, Debug)]
pub struct ExportSpec {
    pub format: ExportFormat,
    pub path: PathBuf,
}

pub(crate) const PREVIEW: &str = "PREVIEW-UNFINISHED.txt";

fn verified(bytes: Vec<u8>, digest: &Sha256Digest) -> ColorizerResult<Vec<u8>> {
    if Sha256Digest::from_bytes(&bytes) != *digest {
        return Err(invalid("source digest mismatch"));
    }
    Ok(bytes)
}

pub(crate) fn page_buffer(
    page: &Page,
    root: &WorkRoot,
    format: ExportFormat,
    preview: bool,
) -> ColorizerResult<(DynamicImage, Vec<u8>, &'static str)> {
    let rendered = root.resolve(&RelativeWorkPath::new(format!(
        "rendered/{}.png",
        page.page_id.as_str()
    ))?)?;
    let passthrough = page.classification == PageClassification::Colored
        && page.layer_rev.is_none()
        && page.rendered_rev.is_none();
    let mut ext = "png";
    let bytes = if preview && rendered.is_file() {
        read_file(&rendered, MAX_PAGE_BYTES)?
    } else if preview || passthrough {
        let canonical = verified(
            read_file(&root.resolve(&page.canonical_relpath)?, MAX_PAGE_BYTES)?,
            &page.canonical_sha256,
        )?;
        if !preview
            && format != ExportFormat::Pdf
            && page.pdf_transform.is_none()
            && page.exif_orientation.is_none_or(|v| v == 1)
        {
            let original = verified(
                read_file(&root.resolve(&page.original_relpath)?, MAX_PAGE_BYTES)?,
                &page.original_sha256,
            )?;
            match image::guess_format(&original).ok() {
                Some(ImageFormat::Png) => ext = "png",
                Some(ImageFormat::Jpeg) if format == ExportFormat::Cbz => ext = "jpg",
                Some(ImageFormat::WebP) if format == ExportFormat::Cbz => ext = "webp",
                _ => ext = "",
            }
            if ext.is_empty() {
                ext = "png";
                canonical
            } else {
                original
            }
        } else {
            canonical
        }
    } else {
        if page.rendered_rev.is_none() || page.rendered_rev != page.review_rev {
            return Err(ColorizerError::Conflict(format!(
                "page {} has no current approved render",
                page.page_id.as_str()
            )));
        }
        read_file(&rendered, MAX_PAGE_BYTES)?
    };
    if ext == "png" && image::guess_format(&bytes).ok() != Some(ImageFormat::Png) {
        return Err(invalid("rendered page is not PNG"));
    }
    let image = images::decode(&bytes, MAX_PIXELS)?.image;
    if (image.width(), image.height()) != (page.width, page.height)
        || images::depth(&image) != page.bit_depth
        || image.color().has_alpha() != page.has_alpha
    {
        return Err(invalid(format!(
            "invalid render dimensions or sample layout for {}",
            page.page_id.as_str()
        )));
    }
    Ok((image, bytes, ext))
}

pub(crate) fn entry_name(index: usize, ext: &str) -> String {
    format!("page-{:05}.{ext}", index + 1)
}

pub fn export_project(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    colorizer_ir::verify_originals_immutable(root, project)?;
    write_export(project, root, spec, false)
}

pub fn export_preview(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    if spec.format != ExportFormat::PngDir {
        return Err(ColorizerError::UnsupportedInput(
            "unfinished previews require a PNG folder".into(),
        ));
    }
    write_export(project, root, spec, true)
}

fn write_export(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
    preview: bool,
) -> ColorizerResult<PackageReport> {
    project.validate()?;
    crate::archive::check_count(project.pages.len())?;
    let parent = spec
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage = tempfile::Builder::new()
        .prefix("colorizer-export-")
        .tempdir_in(parent)?;
    let destination = stage.path().join("payload");
    match spec.format {
        ExportFormat::PngDir => {
            fs::create_dir(&destination)?;
            for (i, page) in project.pages.iter().enumerate() {
                let (_, bytes, ext) = page_buffer(page, root, spec.format, preview)?;
                fs::write(destination.join(entry_name(i, ext)), bytes)?;
            }
            if preview {
                fs::write(
                    destination.join(PREVIEW),
                    "Unfinished preview. Not approved for delivery.\n",
                )?;
            }
        }
        ExportFormat::Cbz => {
            let mut zip = zip::ZipWriter::new(File::create(&destination)?);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (i, page) in project.pages.iter().enumerate() {
                let (_, bytes, ext) = page_buffer(page, root, spec.format, false)?;
                zip.start_file(entry_name(i, ext), options)
                    .map_err(|e| invalid(format!("CBZ write: {e}")))?;
                zip.write_all(&bytes)?;
            }
            zip.finish()
                .map_err(|e| invalid(format!("CBZ finish: {e}")))?
                .sync_all()?;
        }
        ExportFormat::Pdf => {
            let bytes = write_pdf(project, root)?;
            fs::write(&destination, bytes)?;
        }
    }
    let report = verify_at(project, root, &destination, spec.format, preview)?;
    if spec.format == ExportFormat::PngDir {
        if spec.path.symlink_metadata().is_ok() {
            return Err(ColorizerError::Conflict("export destination exists".into()));
        }
        fs::rename(destination, &spec.path)?;
    } else {
        fs::hard_link(destination, &spec.path)?;
    }
    Ok(PackageReport {
        path: spec.path.clone(),
        ..report
    })
}

pub(crate) fn pdf_content(w: u32, h: u32) -> String {
    format!("q\n{w} 0 0 {h} 0 0 cm\n/Scan Do\nQ\n")
}

fn write_pdf(project: &Project, root: &WorkRoot) -> ColorizerResult<Vec<u8>> {
    let mut pdf = Pdf::new();
    let (catalog, tree, info) = (Ref::new(1), Ref::new(2), Ref::new(3));
    let mut refs = Ref::new(4);
    let pages: Vec<_> = (0..project.pages.len()).map(|_| refs.bump()).collect();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree)
        .kids(pages.iter().copied())
        .count(pages.len() as i32);
    pdf.document_info(info)
        .producer(TextStr("Numera Comic Colorizer"));
    for (page, page_ref) in project.pages.iter().zip(pages) {
        let (image, _, _) = page_buffer(page, root, ExportFormat::Pdf, false)?;
        let (w, h) = (image.width(), image.height());
        let image_ref = refs.bump();
        let content_ref = refs.bump();
        let mut out = pdf.page(page_ref);
        out.parent(tree)
            .media_box(Rect::new(0.0, 0.0, w as f32, h as f32))
            .contents(content_ref);
        out.resources().x_objects().pair(Name(b"Scan"), image_ref);
        out.finish();
        pdf.stream(content_ref, pdf_content(w, h).as_bytes());
        let (rgb, alpha) = pdf_channels(&image);
        let rgb = zlib(&rgb)?;
        let alpha_ref = image.color().has_alpha().then(|| refs.bump());
        let mut stream = pdf.image_xobject(image_ref, &rgb);
        stream
            .width(w as i32)
            .height(h as i32)
            .bits_per_component(i32::from(images::depth(&image)))
            .filter(Filter::FlateDecode);
        stream.color_space().device_rgb();
        if let Some(id) = alpha_ref {
            stream.s_mask(id);
        }
        stream.finish();
        if let Some(id) = alpha_ref {
            let alpha = zlib(&alpha)?;
            let mut mask = pdf.image_xobject(id, &alpha);
            mask.width(w as i32)
                .height(h as i32)
                .bits_per_component(i32::from(images::depth(&image)))
                .filter(Filter::FlateDecode);
            mask.color_space().device_gray();
        }
        if pdf.as_bytes().len() as u64 > crate::images::MAX_INPUT {
            return Err(ColorizerError::BudgetExhausted("PDF output size".into()));
        }
    }
    Ok(pdf.finish())
}

fn zlib(bytes: &[u8]) -> ColorizerResult<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

pub(crate) fn pdf_channels(image: &DynamicImage) -> (Vec<u8>, Vec<u8>) {
    let (mut rgb, mut alpha) = (Vec::new(), Vec::new());
    if images::depth(image) == 16 {
        for pixel in image.to_rgba16().pixels() {
            for c in &pixel.0[..3] {
                rgb.extend(c.to_be_bytes());
            }
            if image.color().has_alpha() {
                alpha.extend(pixel.0[3].to_be_bytes());
            }
        }
    } else {
        for pixel in image.to_rgba8().pixels() {
            rgb.extend(&pixel.0[..3]);
            if image.color().has_alpha() {
                alpha.push(pixel.0[3]);
            }
        }
    }
    (rgb, alpha)
}
