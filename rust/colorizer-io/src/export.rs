use crate::{
    images::{self, MAX_PAGE_BYTES, MAX_PIXELS, read_file},
    invalid, metadata,
    output_directory::{Directory, StagingDirectory},
    package::{PackageReport, verify_at},
    pdf::{export_transforms, verify_pdf_originals},
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageClassification, Project, RelativeWorkPath,
    Sha256Digest, WorkRoot,
};
use flate2::{Compression, write::ZlibEncoder};
use image::{DynamicImage, ImageFormat};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use std::{
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ExportFormat {
    PngDir,
    Cbz,
    Pdf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportQuality {
    VeryLow,
    Low,
    Medium,
    High,
    #[default]
    Lossless,
}

impl ExportQuality {
    pub fn jpeg_quality(self) -> Option<u8> {
        match self {
            Self::VeryLow => Some(50),
            Self::Low => Some(68),
            Self::Medium => Some(82),
            Self::High => Some(92),
            Self::Lossless => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExportSpec {
    pub format: ExportFormat,
    pub path: PathBuf,
    pub quality: ExportQuality,
}

impl ExportSpec {
    pub fn new(format: ExportFormat, path: impl Into<PathBuf>) -> Self {
        Self {
            format,
            path: path.into(),
            quality: ExportQuality::Lossless,
        }
    }
}

pub(crate) const PREVIEW: &str = "PREVIEW-UNFINISHED.txt";

#[cfg(test)]
thread_local! {
    static PASSTHROUGH_DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ZIP_TEST_LIMIT: std::cell::Cell<u64> = const { std::cell::Cell::new(crate::images::MAX_INPUT) };
}

fn verified(bytes: Vec<u8>, digest: &Sha256Digest) -> ColorizerResult<Vec<u8>> {
    if Sha256Digest::from_bytes(&bytes) != *digest {
        return Err(invalid("source digest mismatch"));
    }
    Ok(bytes)
}

fn is_color_passthrough(page: &Page) -> bool {
    page.classification == PageClassification::Colored
        && page.layer_rev.is_none()
        && page.rendered_rev.is_none()
}

pub(crate) fn page_buffer(
    page: &Page,
    root: &WorkRoot,
    format: ExportFormat,
    preview: bool,
    select_exact: bool,
) -> ColorizerResult<(DynamicImage, Vec<u8>, &'static str)> {
    let rendered = root.resolve(&RelativeWorkPath::new(format!(
        "rendered/{}.png",
        page.page_id.as_str()
    ))?)?;
    let bytes = if preview && page.rendered_rev.is_some() && rendered.is_file() {
        read_file(&rendered, Page::MAX_PNG_BYTES)?
    } else if preview || is_color_passthrough(page) {
        verified(
            read_file(
                &root.resolve(&page.canonical_relpath)?,
                Page::MAX_INPUT_BYTES,
            )?,
            &page.canonical_sha256,
        )?
    } else {
        if !page.has_current_review() {
            return Err(ColorizerError::Conflict(format!(
                "page {} has no current approved render",
                page.page_id.as_str()
            )));
        }
        read_file(&rendered, Page::MAX_PNG_BYTES)?
    };
    if image::guess_format(&bytes).ok() != Some(ImageFormat::Png) {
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
    // A decoder update can change an original's pixels without changing its digest.
    // Always use the reviewed PNG as the source for re-encoding and package QA.
    if select_exact
        && !preview
        && is_color_passthrough(page)
        && format != ExportFormat::Pdf
        && page.pdf_transform.is_none()
        && page.exif_orientation.is_none_or(|v| v == 1)
    {
        let original = verified(
            read_file(&root.resolve(&page.original_relpath)?, MAX_PAGE_BYTES)?,
            &page.original_sha256,
        )?;
        let ext = match image::guess_format(&original).ok() {
            Some(ImageFormat::Png) => Some("png"),
            Some(ImageFormat::Jpeg) if format == ExportFormat::Cbz => Some("jpg"),
            Some(ImageFormat::WebP) if format == ExportFormat::Cbz => Some("webp"),
            _ => None,
        };
        if let Some(ext) = ext {
            let same = if original == bytes {
                true
            } else {
                #[cfg(test)]
                PASSTHROUGH_DECODES.with(|count| count.set(count.get() + 1));
                images::same_pixels(&images::decode(&original, MAX_PIXELS)?.image, &image)
            };
            if same {
                return Ok((image, original, ext));
            }
        }
    }
    Ok((image, bytes, "png"))
}

pub(crate) fn pdf_page_buffer(
    page: &Page,
    root: &WorkRoot,
    preview: bool,
) -> ColorizerResult<(DynamicImage, Option<Vec<u8>>)> {
    let (image, _, _) = page_buffer(page, root, ExportFormat::Pdf, preview, false)?;
    let profile = if is_color_passthrough(page) && page.pdf_transform.is_none() {
        let original = verified(
            read_file(&root.resolve(&page.original_relpath)?, MAX_PAGE_BYTES)?,
            &page.original_sha256,
        )?;
        images::embedded_rgb_icc(&original)?
    } else {
        None
    };
    Ok((image, profile))
}

pub(crate) fn entry_name(index: usize, ext: &str) -> String {
    format!("page-{:05}.{ext}", index + 1)
}

pub fn export_project(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    export_reviewed(root, Some(project), spec)
}

/// Export the committed project, retaining its review authorization through delivery.
pub fn export_current_project(
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    export_reviewed(root, None, spec)
}

fn export_reviewed(
    root: &WorkRoot,
    expected: Option<&Project>,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    let approval = colorizer_review::PublicationApproval::acquire(root, expected)?;
    encode_final(approval.project(), root, spec, || approval.check_current())
}

fn encode_final(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
    check_current: impl FnOnce() -> ColorizerResult<()>,
) -> ColorizerResult<PackageReport> {
    if spec.format == ExportFormat::Pdf {
        verify_pdf_originals(root, project)?;
    } else {
        colorizer_ir::verify_originals_immutable(root, project)?;
    }
    write_export(project, root, spec, false, check_current)
}

pub fn export_preview(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    if spec.format != ExportFormat::PngDir || spec.quality != ExportQuality::Lossless {
        return Err(ColorizerError::UnsupportedInput(
            "unfinished previews require a PNG folder".into(),
        ));
    }
    write_export(project, root, spec, true, || Ok(()))
}

fn write_export(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
    preview: bool,
    check_current: impl FnOnce() -> ColorizerResult<()>,
) -> ColorizerResult<PackageReport> {
    project.validate()?;
    crate::archive::check_count(project.pages.len())?;
    let comic_info = if spec.format == ExportFormat::Cbz {
        metadata::export(project)?
    } else {
        None
    };
    let parent = spec
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let leaf = spec
        .path
        .file_name()
        .ok_or_else(|| invalid("export destination needs a filename"))?;
    // Path::file_name normalizes trailing separators and a final "." component.
    // File exports must address the same leaf the caller actually supplied.
    if spec.format != ExportFormat::PngDir
        && !spec
            .path
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(leaf.as_encoded_bytes())
    {
        return Err(invalid("file export destination must end in a filename"));
    }
    let parent = Directory::existing(parent)?;
    let stage = StagingDirectory::new(&parent)?;
    let staged = &stage.directory;
    let destination = staged.path().join("payload");
    let quality = spec.quality.jpeg_quality();
    match spec.format {
        ExportFormat::PngDir => {
            fs::create_dir(&destination)?;
            for (i, page) in project.pages.iter().enumerate() {
                let (name, bytes) = raster_payload(page, root, spec.format, preview, i, quality)?;
                fs::write(destination.join(name), bytes)?;
            }
            if preview {
                fs::write(
                    destination.join(PREVIEW),
                    "Unfinished preview. Not approved for delivery.\n",
                )?;
            }
        }
        ExportFormat::Cbz => {
            let limit = crate::images::MAX_INPUT;
            #[cfg(test)]
            let limit = ZIP_TEST_LIMIT.with(|value| value.get().min(limit));
            let mut zip = zip::ZipWriter::new(BoundedZipWriter {
                inner: File::create(&destination)?,
                limit,
            });
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (i, page) in project.pages.iter().enumerate() {
                let (name, bytes) = raster_payload(page, root, spec.format, false, i, quality)?;
                zip.start_file(name, options).map_err(zip_error)?;
                zip.write_all(&bytes).map_err(zip_io_error)?;
            }
            if let Some(xml) = comic_info {
                zip.start_file(metadata::NAME, options).map_err(zip_error)?;
                zip.write_all(xml.as_bytes()).map_err(zip_io_error)?;
            }
            zip.finish().map_err(zip_error)?.inner.sync_all()?;
        }
        ExportFormat::Pdf => {
            let bytes = write_pdf(project, root, quality, false)?;
            fs::write(&destination, bytes)?;
        }
    }
    let report = verify_at(project, root, &destination, spec.format, preview)?;
    if report.lossless_verified != quality.is_none() {
        return Err(invalid(
            "package encoding differs from requested export quality",
        ));
    }
    check_current()?;
    staged.ensure_attached()?;
    if spec.format == ExportFormat::PngDir {
        parent.publish_directory(staged, "payload", leaf)?;
    } else {
        fs::hard_link(&destination, parent.path().join(leaf))?;
    }
    Ok(PackageReport {
        path: spec.path.clone(),
        ..report
    })
}

pub(crate) fn write_pdf(
    project: &Project,
    root: &WorkRoot,
    quality: Option<u8>,
    preview: bool,
) -> ColorizerResult<Vec<u8>> {
    let mut pdf = Pdf::new();
    let (catalog, tree, info) = (Ref::new(1), Ref::new(2), Ref::new(3));
    let mut refs = Ref::new(4);
    let pages: Vec<_> = (0..project.pages.len()).map(|_| refs.bump()).collect();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree)
        .kids(pages.iter().copied())
        .count(pages.len() as i32);
    let mut details = pdf.document_info(info);
    details.producer(TextStr("Numera Comic Colorizer"));
    if preview {
        details.title(TextStr(crate::private_pdf::PROOF_LABEL));
    }
    details.finish();
    let proof_font = preview.then(|| {
        let font = refs.bump();
        pdf.type1_font(font).base_font(Name(b"Helvetica-Bold"));
        font
    });
    let transforms = export_transforms(root, project)?;
    for ((page, page_ref), geometry) in project.pages.iter().zip(pages).zip(transforms) {
        let (image, profile) = pdf_page_buffer(page, root, preview)?;
        let (w, h) = (image.width(), image.height());
        let image_ref = refs.bump();
        let content_ref = refs.bump();
        let [mx0, my0, mx1, my1] = geometry.media_box;
        let [x0, y0, x1, y1] = geometry.effective_box();
        let mut out = pdf.page(page_ref);
        out.parent(tree)
            .media_box(Rect::new(mx0, my0, mx1, my1))
            .contents(content_ref);
        if geometry.crop_box.is_some() {
            out.crop_box(Rect::new(x0, y0, x1, y1));
        }
        if geometry.rotation_deg != 0 {
            out.rotate(i32::from(geometry.rotation_deg));
        }
        let mut resources = out.resources();
        resources.x_objects().pair(Name(b"Scan"), image_ref);
        if let Some(font) = proof_font {
            resources.fonts().pair(Name(b"Proof"), font);
        }
        resources.finish();
        out.finish();
        let (width_pt, height_pt) = (x1 - x0, y1 - y0);
        // Undo the rotation in the imported raster before the viewer applies /Rotate.
        let matrix = match geometry.rotation_deg {
            90 => [0.0, height_pt, -width_pt, 0.0, x1, y0],
            180 => [-width_pt, 0.0, 0.0, -height_pt, x1, y1],
            270 => [0.0, -height_pt, width_pt, 0.0, x0, y1],
            _ => [width_pt, 0.0, 0.0, height_pt, x0, y0],
        };
        let mut placement = Content::new();
        placement
            .save_state()
            .transform(matrix)
            .x_object(Name(b"Scan"));
        let content = if preview {
            let mut content = placement.finish().into_vec();
            content.extend_from_slice(crate::private_pdf::PROOF_MARKER);
            content
        } else {
            placement.restore_state();
            placement.finish().into_vec()
        };
        pdf.stream(content_ref, &content);
        let (rgb, alpha, depth, filter) = if let Some(q) = quality {
            (jpeg(&image, q)?, Vec::new(), 8, Filter::DctDecode)
        } else {
            let (rgb, alpha) = pdf_channels(&image);
            (
                zlib(&rgb)?,
                alpha,
                i32::from(images::depth(&image)),
                Filter::FlateDecode,
            )
        };
        let alpha_ref = (quality.is_none() && image.color().has_alpha()).then(|| refs.bump());
        let profile_ref = profile.as_deref().map(|bytes| {
            let id = refs.bump();
            pdf.icc_profile(id, bytes).n(3).alternate().device_rgb();
            id
        });
        let mut stream = pdf.image_xobject(image_ref, &rgb);
        stream
            .width(w as i32)
            .height(h as i32)
            .bits_per_component(depth)
            .filter(filter);
        if let Some(id) = profile_ref {
            stream.color_space().icc_based(id);
        } else {
            stream.color_space().device_rgb();
        }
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

fn raster_payload(
    page: &Page,
    root: &WorkRoot,
    format: ExportFormat,
    preview: bool,
    index: usize,
    quality: Option<u8>,
) -> ColorizerResult<(String, Vec<u8>)> {
    let (image, bytes, ext) = page_buffer(page, root, format, preview, quality.is_none())?;
    match quality {
        Some(q) => Ok((format!("{:04}.jpg", index + 1), jpeg(&image, q)?)),
        None => Ok((entry_name(index, ext), bytes)),
    }
}

struct BoundedZipWriter<W> {
    inner: W,
    limit: u64,
}

impl<W: Write + Seek> Write for BoundedZipWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self
            .inner
            .stream_position()?
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > self.limit)
        {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "CBZ output byte limit",
            ));
        }
        self.inner.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for BoundedZipWriter<W> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

fn zip_io_error(error: io::Error) -> ColorizerError {
    if error.kind() == io::ErrorKind::FileTooLarge {
        ColorizerError::BudgetExhausted("CBZ output byte limit".into())
    } else {
        error.into()
    }
}

fn zip_error(error: zip::result::ZipError) -> ColorizerError {
    match error {
        zip::result::ZipError::Io(error) => zip_io_error(error),
        error => invalid(format!("CBZ write: {error}")),
    }
}

pub(crate) fn white_rgb(image: &DynamicImage) -> image::RgbImage {
    let rgba = image.to_rgba16();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u64::from);
        let max = u64::from(u16::MAX);
        image::Rgb([r, g, b].map(|c| ((c * a + max * (max - a) + max * 128) / (max * 257)) as u8))
    })
}

fn jpeg(image: &DynamicImage, quality: u8) -> ColorizerResult<Vec<u8>> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
        .encode_image(&white_rgb(image))
        .map_err(|e| invalid(format!("JPEG encode: {e}")))?;
    Ok(bytes)
}

pub(crate) fn zlib(bytes: &[u8]) -> ColorizerResult<Vec<u8>> {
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

#[cfg(test)]
#[path = "../tests/encoding/mod.rs"]
mod encoding_tests;
