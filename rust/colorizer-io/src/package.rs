mod pdf_checks;

use crate::{
    archive::ZipPages,
    export::{
        ExportFormat, PREVIEW, entry_name, page_buffer, pdf_channels, pdf_page_buffer, white_rgb,
    },
    images::{self, MAX_INPUT, MAX_PAGE_BYTES, read_file, read_limited},
    invalid, metadata, pdf,
};
use colorizer_ir::{ColorizerError, ColorizerResult, PdfTransform, Project, WorkRoot};
use lopdf::{Dictionary, Document, Object, Stream, content::Content};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PackageReport {
    pub path: PathBuf,
    pub format: ExportFormat,
    pub page_count: usize,
    pub preview: bool,
    pub lossless_verified: bool,
}

pub fn verify_package(
    project: &Project,
    root: &WorkRoot,
    path: &Path,
) -> ColorizerResult<PackageReport> {
    project.validate()?;
    let format = if path.is_dir() {
        ExportFormat::PngDir
    } else {
        // Explicit export formats can have any filename. Prefer the container we wrote.
        let mut reader = BufReader::new(colorizer_ir::open_regular_input(path, MAX_INPUT)?);
        let header = reader.fill_buf()?;
        if header.starts_with(b"%PDF-") {
            ExportFormat::Pdf
        } else if header.starts_with(b"PK\x03\x04") {
            ExportFormat::Cbz
        } else {
            match path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("cbz") => ExportFormat::Cbz,
                Some("pdf") => ExportFormat::Pdf,
                _ => {
                    return Err(ColorizerError::UnsupportedInput(
                        "unknown package type".into(),
                    ));
                }
            }
        }
    };
    if format == ExportFormat::Pdf {
        pdf::verify_pdf_originals(root, project)?;
    } else {
        colorizer_ir::verify_originals_immutable(root, project)?;
    }
    verify_at(project, root, path, format, false)
}

fn same_count(actual: usize, expected: usize) -> ColorizerResult<()> {
    if actual != expected {
        return Err(invalid(format!(
            "package count mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

// A single export preset applies to every page. An original JPEG kept byte
// for byte has a page-xxxxx name and belongs to the exact family.
#[derive(Default)]
struct Encoding(Option<bool>);
impl Encoding {
    fn record(&mut self, lossless: bool) -> ColorizerResult<()> {
        if self.0.is_some_and(|prior| prior != lossless) {
            return Err(invalid(
                "mixed lossless and recompressed pages in one delivery",
            ));
        }
        self.0 = Some(lossless);
        Ok(())
    }
    fn lossless(self) -> ColorizerResult<bool> {
        self.0.ok_or_else(|| invalid("empty package"))
    }
}

fn verify_raster(
    project: &Project,
    root: &WorkRoot,
    format: ExportFormat,
    preview: bool,
    i: usize,
    named: &str,
    (size, mut reader): (u64, impl Read),
) -> ColorizerResult<bool> {
    let page = &project.pages[i];
    let recompressed = !preview
        && ["jpg", "jpeg"]
            .iter()
            .any(|ext| named == format!("{:04}.{ext}", i + 1));
    let (expected, original, ext) = page_buffer(page, root, format, preview, !recompressed)?;
    if recompressed {
        let bytes = read_limited(reader, size.min(MAX_PAGE_BYTES))?;
        if bytes.len() as u64 != size {
            return Err(invalid("JPEG member size mismatch"));
        }
        verify_jpeg(&bytes, &expected, false)?;
        return Ok(false);
    }
    if named != entry_name(i, ext) {
        return Err(invalid(format!(
            "package page order or name mismatch: {named}"
        )));
    }
    // page_buffer has already decoded the approved bytes and, for a
    // passthrough, compared their pixels with the canonical page. Require
    // exact equality including EOF without allocating a second full image.
    let mismatch = || {
        invalid(format!(
            "package bytes differ from the approved file on page {}",
            i + 1
        ))
    };
    if size != original.len() as u64 {
        return Err(mismatch());
    }
    let mut buffer = vec![0; 64 * 1024];
    for block in original.chunks(buffer.len()) {
        reader.read_exact(&mut buffer[..block.len()])?;
        if &buffer[..block.len()] != block {
            return Err(mismatch());
        }
    }
    if reader.read(&mut buffer[..1])? != 0 {
        return Err(mismatch());
    }
    Ok(true)
}

fn verify_jpeg(
    bytes: &[u8],
    expected: &image::DynamicImage,
    embedded: bool,
) -> ColorizerResult<()> {
    if image::guess_format(bytes).ok() != Some(image::ImageFormat::Jpeg) {
        return Err(invalid("expected JPEG data"));
    }
    let actual = images::decode(
        bytes,
        u64::from(expected.width()) * u64::from(expected.height()),
    )?;
    // A PDF viewer uses the XObject grid and page matrix, not EXIF.
    if embedded && actual.orientation.is_some_and(|n| n != 1) {
        return Err(invalid("unexpected EXIF orientation in a PDF JPEG"));
    }
    let actual = actual.image;
    if (actual.width(), actual.height()) != (expected.width(), expected.height()) {
        return Err(invalid("JPEG dimensions differ from the approved page"));
    }
    let expected = white_rgb(expected);
    let actual = actual.into_rgb8();
    let mut errors = [0u64; 3];
    for (a, b) in actual.pixels().zip(expected.pixels()) {
        for (i, error) in errors.iter_mut().enumerate() {
            *error += u64::from(a.0[i].abs_diff(b.0[i]));
        }
    }
    if errors
        .iter()
        .any(|&e| e > 25 * u64::from(expected.width()) * u64::from(expected.height()))
    {
        return Err(invalid(
            "JPEG color error exceeds the per-channel mean limit of 25",
        ));
    }
    Ok(())
}

pub(crate) fn verify_at(
    project: &Project,
    root: &WorkRoot,
    path: &Path,
    format: ExportFormat,
    preview: bool,
) -> ColorizerResult<PackageReport> {
    crate::archive::check_count(project.pages.len())?;
    let mut encoding = Encoding::default();
    match format {
        ExportFormat::PngDir => {
            if path.join(PREVIEW).is_file() != preview {
                return Err(invalid(
                    "package preview marker does not match expected status",
                ));
            }
            let mut entries = Vec::new();
            for item in fs::read_dir(path)? {
                let item = item?;
                let name = item
                    .file_name()
                    .into_string()
                    .map_err(|_| invalid("package file name is not UTF-8"))?;
                if preview && name == PREVIEW {
                    continue;
                }
                if !item.file_type()?.is_file() {
                    return Err(invalid("unexpected package entry type"));
                }
                entries.push((name, item.path()));
                if entries.len() > project.pages.len() {
                    return Err(invalid("extra package entries"));
                }
            }
            same_count(entries.len(), project.pages.len())?;
            entries.sort_by(|a, b| crate::natural_cmp(&a.0, &b.0));
            for (i, (name, path)) in entries.into_iter().enumerate() {
                let file = colorizer_ir::open_regular_input(&path, MAX_INPUT)?;
                encoding.record(verify_raster(
                    project,
                    root,
                    format,
                    preview,
                    i,
                    &name,
                    (file.metadata()?.len(), file),
                )?)?;
            }
        }
        ExportFormat::Cbz => {
            let mut zip = ZipPages::delivery(path)?;
            let has_metadata = metadata::expected(project);
            same_count(
                zip.member_count,
                project.pages.len() + usize::from(has_metadata),
            )?;
            same_count(zip.entries.len(), project.pages.len())?;
            match (has_metadata, zip.comic_info.take()) {
                (true, Some((name, index)))
                    if name == metadata::NAME && index == project.pages.len() =>
                {
                    metadata::verify(project, &zip.read(index)?)?;
                }
                (false, None) => (),
                _ => {
                    return Err(invalid(
                        "missing or unexpected ComicInfo.xml in CBZ package",
                    ));
                }
            }
            for (i, (name, index)) in std::mem::take(&mut zip.entries).into_iter().enumerate() {
                if index != i {
                    return Err(invalid("CBZ entries are not in page order"));
                }
                encoding.record(verify_raster(
                    project,
                    root,
                    format,
                    false,
                    i,
                    &name,
                    zip.member(index)?,
                )?)?;
            }
        }
        ExportFormat::Pdf => encoding.record(verify_pdf(project, root, path, preview)?)?,
    }
    Ok(PackageReport {
        path: path.to_path_buf(),
        format,
        page_count: project.pages.len(),
        preview,
        lossless_verified: encoding.lossless()?,
    })
}

fn pdf_get<T>(r: lopdf::Result<T>) -> ColorizerResult<T> {
    r.map_err(|e| invalid(format!("PDF package: {e}")))
}

fn exact_keys(d: &Dictionary, keys: &[&[u8]]) -> ColorizerResult<()> {
    if d.iter().any(|(k, _)| !keys.contains(&k.as_slice())) {
        return Err(invalid("unexpected PDF package dictionary entry"));
    }
    Ok(())
}

fn dictionary_stream<'a>(
    pdf: &'a Document,
    d: &Dictionary,
    k: &[u8],
) -> ColorizerResult<&'a Stream> {
    let id = pdf_get(d.get(k).and_then(Object::as_reference))?;
    pdf_get(pdf.get_object(id).and_then(Object::as_stream))
}

fn check_stream(s: &Stream, w: u32, h: u32, depth: u8, expected: &[u8]) -> ColorizerResult<()> {
    exact_keys(
        &s.dict,
        &[
            b"Type",
            b"Subtype",
            b"Width",
            b"Height",
            b"BitsPerComponent",
            b"ColorSpace",
            b"SMask",
            b"Length",
            b"Filter",
        ],
    )?;
    if pdf_get(s.dict.get(b"Type").and_then(Object::as_name))? != b"XObject"
        || pdf_get(s.dict.get(b"Subtype").and_then(Object::as_name))? != b"Image"
        || pdf_get(s.dict.get(b"Filter").and_then(Object::as_name))? != b"FlateDecode"
    {
        return Err(invalid("PDF image is not the expected Flate image"));
    }
    let number = |key: &[u8]| pdf_get(s.dict.get(key).and_then(Object::as_i64));
    if number(b"Width")? != i64::from(w)
        || number(b"Height")? != i64::from(h)
        || number(b"BitsPerComponent")? != i64::from(depth)
    {
        return Err(invalid("PDF image sample layout mismatch"));
    }
    pdf_checks::samples(&s.content, expected)
}

fn check_pdf_color_space(
    doc: &Document,
    stream: &Stream,
    device: &[u8],
    expected_profile: Option<&[u8]>,
) -> ColorizerResult<()> {
    let space = pdf_get(stream.dict.get(b"ColorSpace"))?;
    let Some(expected) = expected_profile else {
        if space.as_name().ok() == Some(device) {
            return Ok(());
        }
        return Err(invalid("unexpected PDF image color space"));
    };
    let Ok(items) = space.as_array() else {
        return Err(invalid("missing source ICC profile in PDF image"));
    };
    let [Object::Name(name), Object::Reference(id)] = items.as_slice() else {
        return Err(invalid("invalid PDF ICC color space"));
    };
    if name.as_slice() != b"ICCBased" {
        return Err(invalid("invalid PDF ICC color space"));
    }
    let profile = pdf_get(doc.get_object(*id).and_then(Object::as_stream))?;
    exact_keys(&profile.dict, &[b"N", b"Alternate", b"Length"])?;
    if pdf_get(profile.dict.get(b"N").and_then(Object::as_i64))? != 3
        || pdf_get(profile.dict.get(b"Alternate").and_then(Object::as_name))? != device
        || pdf_get(profile.dict.get(b"Length").and_then(Object::as_i64))? != expected.len() as i64
        || profile.content.as_slice() != expected
    {
        return Err(invalid(
            "PDF ICC profile differs from the original RGB profile",
        ));
    }
    Ok(())
}

fn matches_points(actual: &[f32], expected: &[f32]) -> bool {
    actual.iter().zip(expected).all(|(&a, &b)| {
        let tolerance = if b == 0.0 {
            0.0
        } else {
            b.abs() * (2.0 * f32::EPSILON)
        };
        a.is_finite() && (a - b).abs() <= tolerance
    })
}

fn placement_matches(operands: &[Object], expected: &PdfTransform) -> ColorizerResult<bool> {
    let mut matrix = [0.0; 6];
    if operands.len() != matrix.len() {
        return Ok(false);
    }
    for (out, value) in matrix.iter_mut().zip(operands) {
        *out = pdf_get(value.as_float())?;
    }
    let [a, b, c, d, e, f] = matrix;
    let [x0, y0, x1, y1] = expected.effective_box();
    // Verify the images of the origin and both axis vectors in PDF user space.
    let origin_and_axes = match expected.rotation_deg {
        90 => [x1, y0, 0.0, y1 - y0, x0 - x1, 0.0],
        180 => [x1, y1, x0 - x1, 0.0, 0.0, y0 - y1],
        270 => [x0, y1, 0.0, y0 - y1, x1 - x0, 0.0],
        _ => [x0, y0, x1 - x0, 0.0, 0.0, y1 - y0],
    };
    Ok(matches_points(&[e, f, a, b, c, d], &origin_and_axes))
}

fn verify_pdf(
    project: &Project,
    root: &WorkRoot,
    path: &Path,
    preview: bool,
) -> ColorizerResult<bool> {
    let mut encoding = Encoding::default();
    let bytes = read_file(path, MAX_INPUT)?;
    let doc = pdf::inspect(&bytes)?;
    let ids = pdf_checks::pages(&doc)?;
    same_count(ids.len(), project.pages.len())?;
    let transforms = pdf::export_transforms(root, project)?;
    for (i, (id, geometry)) in ids.into_iter().zip(transforms).enumerate() {
        let page = &project.pages[i];
        let (expected, profile) = pdf_page_buffer(page, root, preview)?;
        let d = pdf_get(doc.get_dictionary(id))?;
        exact_keys(
            d,
            &[
                b"Type",
                b"Parent",
                b"MediaBox",
                b"CropBox",
                b"Rotate",
                b"Contents",
                b"Resources",
            ],
        )?;
        let actual = pdf::read_transform(&doc, d, geometry.dpi)?;
        if !matches_points(&actual.media_box, &geometry.media_box) {
            return Err(invalid(format!(
                "PDF page box differs from approved geometry on page {}",
                i + 1
            )));
        }
        if actual.crop_box.is_some() != geometry.crop_box.is_some()
            || !matches_points(&actual.effective_box(), &geometry.effective_box())
        {
            return Err(invalid(format!(
                "PDF crop box differs from approved geometry on page {}",
                i + 1
            )));
        }
        if actual.rotation_deg != geometry.rotation_deg {
            return Err(invalid(format!(
                "PDF page {} rotation differs from approved geometry",
                i + 1
            )));
        }
        let content = dictionary_stream(&doc, d, b"Contents")?;
        exact_keys(&content.dict, &[b"Length"])?;
        if content.content.len() > 4096 {
            return Err(invalid("PDF placement stream exceeds size limit"));
        }
        let proof_placement;
        let content = if preview {
            let original = content
                .content
                .strip_suffix(crate::private_pdf::PROOF_MARKER)
                .ok_or_else(|| invalid("private PDF proof lacks its visible unfinished marker"))?;
            proof_placement = [original, b"\nQ\n"].concat();
            proof_placement.as_slice()
        } else {
            &content.content
        };
        let ops = pdf_get(Content::decode_strict(content))?.operations;
        let [save, cm, draw, restore] = ops.as_slice() else {
            return Err(invalid("unexpected PDF placement operators"));
        };
        if save.operator != "q"
            || !save.operands.is_empty()
            || cm.operator != "cm"
            || draw.operator != "Do"
            || draw.operands != [Object::Name(b"Scan".to_vec())]
            || restore.operator != "Q"
            || !restore.operands.is_empty()
        {
            return Err(invalid("unexpected PDF placement operators"));
        }
        if !placement_matches(&cm.operands, &geometry)? {
            return Err(invalid(format!(
                "PDF placement matrix differs on page {}",
                i + 1
            )));
        }
        let (w, h) = (page.width, page.height);
        let resources = pdf_get(d.get(b"Resources").and_then(Object::as_dict))?;
        if preview {
            exact_keys(resources, &[b"XObject", b"Font"])?;
            let fonts = pdf_get(resources.get(b"Font").and_then(Object::as_dict))?;
            exact_keys(fonts, &[b"Proof"])?;
            let font = pdf_get(fonts.get(b"Proof").and_then(Object::as_reference))?;
            let font = pdf_get(doc.get_dictionary(font))?;
            exact_keys(font, &[b"Type", b"Subtype", b"BaseFont"])?;
            if pdf_get(font.get(b"Type").and_then(Object::as_name))? != b"Font"
                || pdf_get(font.get(b"Subtype").and_then(Object::as_name))? != b"Type1"
                || pdf_get(font.get(b"BaseFont").and_then(Object::as_name))? != b"Helvetica-Bold"
            {
                return Err(invalid("private PDF proof marker font differs"));
            }
        } else {
            exact_keys(resources, &[b"XObject"])?;
        }
        let objects = pdf_get(resources.get(b"XObject").and_then(Object::as_dict))?;
        exact_keys(objects, &[b"Scan"])?;
        let scan = dictionary_stream(&doc, objects, b"Scan")?;
        check_pdf_color_space(&doc, scan, b"DeviceRGB", profile.as_deref())?;
        if scan.dict.get(b"Filter").and_then(Object::as_name).ok() == Some(b"DCTDecode") {
            exact_keys(
                &scan.dict,
                &[
                    b"Type",
                    b"Subtype",
                    b"Width",
                    b"Height",
                    b"BitsPerComponent",
                    b"ColorSpace",
                    b"Length",
                    b"Filter",
                ],
            )?;
            let name = |key: &[u8]| pdf_get(scan.dict.get(key).and_then(Object::as_name));
            let number = |key: &[u8]| pdf_get(scan.dict.get(key).and_then(Object::as_i64));
            if name(b"Type")? != b"XObject"
                || name(b"Subtype")? != b"Image"
                || number(b"Width")? != i64::from(w)
                || number(b"Height")? != i64::from(h)
                || number(b"BitsPerComponent")? != 8
            {
                return Err(invalid("invalid PDF JPEG image layout"));
            }
            encoding.record(false)?;
            verify_jpeg(&scan.content, &expected, true)?;
            continue;
        }
        encoding.record(true)?;
        let (rgb, alpha) = pdf_channels(&expected);
        check_stream(scan, w, h, page.bit_depth, &rgb)?;
        if page.has_alpha {
            let mask = dictionary_stream(&doc, &scan.dict, b"SMask")?;
            if mask.dict.has(b"SMask") {
                return Err(invalid("unexpected nested PDF alpha mask"));
            }
            check_pdf_color_space(&doc, mask, b"DeviceGray", None)?;
            check_stream(mask, w, h, page.bit_depth, &alpha)?;
        } else if scan.dict.has(b"SMask") {
            return Err(invalid("unexpected PDF alpha mask"));
        }
    }
    encoding.lossless()
}
