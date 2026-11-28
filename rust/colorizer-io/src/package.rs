use crate::{
    archive::ZipPages,
    export::{ExportFormat, PREVIEW, entry_name, page_buffer, pdf_channels, white_rgb},
    images::{self, MAX_INPUT, MAX_PAGE_BYTES, MAX_PIXELS, read_file, read_limited},
    invalid, pdf,
};
use colorizer_ir::{ColorizerError, ColorizerResult, Project, WorkRoot};
use flate2::bufread::ZlibDecoder;
use lopdf::{Dictionary, Document, Object, Stream, content::Content};
use std::{
    fs,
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
    colorizer_ir::verify_originals_immutable(root, project)?;
    let format = if path.is_dir() {
        ExportFormat::PngDir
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
    };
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

fn verify_raster(
    project: &Project,
    root: &WorkRoot,
    format: ExportFormat,
    preview: bool,
    i: usize,
    named: &str,
    bytes: &[u8],
) -> ColorizerResult<bool> {
    let page = &project.pages[i];
    let (expected, original, ext) = page_buffer(page, root, format, preview)?;
    if !preview
        && ["jpg", "jpeg"]
            .iter()
            .any(|ext| named == format!("{:04}.{ext}", i + 1))
    {
        verify_jpeg(bytes, &expected)?;
        return Ok(false);
    }
    if named != entry_name(i, ext) {
        return Err(invalid(format!(
            "package page order or name mismatch: {named}"
        )));
    }
    let actual = images::decode(bytes, MAX_PIXELS)?.image;
    if actual.color() != expected.color()
        || (actual.width(), actual.height()) != (expected.width(), expected.height())
        || actual.as_bytes() != expected.as_bytes()
    {
        return Err(invalid(format!("package pixel mismatch on page {}", i + 1)));
    }
    if bytes != original {
        return Err(invalid(format!(
            "package bytes differ from the approved file on page {}",
            i + 1
        )));
    }
    Ok(true)
}

fn verify_jpeg(bytes: &[u8], expected: &image::DynamicImage) -> ColorizerResult<()> {
    if image::guess_format(bytes).ok() != Some(image::ImageFormat::Jpeg) {
        return Err(invalid("expected JPEG data"));
    }
    let actual = images::decode(
        bytes,
        u64::from(expected.width()) * u64::from(expected.height()),
    )?
    .image;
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
    let mut lossless_verified = true;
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
                lossless_verified &= verify_raster(
                    project,
                    root,
                    format,
                    preview,
                    i,
                    &name,
                    &read_file(&path, MAX_PAGE_BYTES)?,
                )?;
            }
        }
        ExportFormat::Cbz => {
            let mut zip = ZipPages::open(path, false, &mut Vec::new())?;
            same_count(zip.member_count, project.pages.len())?;
            same_count(zip.entries.len(), project.pages.len())?;
            for (i, (name, index)) in std::mem::take(&mut zip.entries).into_iter().enumerate() {
                if index != i {
                    return Err(invalid("CBZ entries are not in page order"));
                }
                lossless_verified &=
                    verify_raster(project, root, format, false, i, &name, &zip.read(index)?)?;
            }
        }
        ExportFormat::Pdf => lossless_verified = verify_pdf(project, root, path)?,
    }
    Ok(PackageReport {
        path: path.to_path_buf(),
        format,
        page_count: project.pages.len(),
        preview,
        lossless_verified,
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

fn check_stream(
    s: &Stream,
    w: u32,
    h: u32,
    depth: u8,
    color: &[u8],
    expected: &[u8],
) -> ColorizerResult<()> {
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
        || pdf_get(s.dict.get(b"ColorSpace").and_then(Object::as_name))? != color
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
    let mut decoder = ZlibDecoder::new(s.content.as_slice());
    let actual = read_limited(&mut decoder, expected.len() as u64)?;
    if actual != expected || decoder.total_in() != s.content.len() as u64 {
        return Err(invalid("PDF decompressed pixels or stream length differ"));
    }
    Ok(())
}

fn pdf_rotation<'a>(doc: &'a Document, mut page: &'a Dictionary) -> ColorizerResult<i64> {
    for _ in 0..64 {
        if page.has(b"Rotate") {
            return Ok(pdf_get(page.get(b"Rotate").and_then(Object::as_i64))?.rem_euclid(360));
        }
        if !page.has(b"Parent") {
            return Ok(0);
        }
        let parent = pdf_get(page.get(b"Parent").and_then(Object::as_reference))?;
        page = pdf_get(doc.get_dictionary(parent))?;
    }
    Err(invalid(
        "PDF rotation inheritance exceeds the page tree depth limit",
    ))
}

fn matches_numbers(actual: &[Object], expected: &[f32]) -> ColorizerResult<bool> {
    if actual.len() != expected.len() {
        return Ok(false);
    }
    for (actual, expected) in actual.iter().zip(expected) {
        let actual = pdf_get(actual.as_float())?;
        if !actual.is_finite() || (actual - expected).abs() > 1e-3 {
            return Ok(false);
        }
    }
    Ok(true)
}

fn verify_pdf(project: &Project, root: &WorkRoot, path: &Path) -> ColorizerResult<bool> {
    let mut lossless = true;
    let bytes = read_file(path, MAX_INPUT)?;
    let doc = pdf::inspect(&bytes)?;
    let ids = doc
        .page_iter()
        .take(crate::archive::MAX_PAGES + 1)
        .collect::<Vec<_>>();
    same_count(ids.len(), project.pages.len())?;
    for (i, id) in ids.into_iter().enumerate() {
        let page = &project.pages[i];
        let (expected, _, _) = page_buffer(page, root, ExportFormat::Pdf, false)?;
        let d = pdf_get(doc.get_dictionary(id))?;
        exact_keys(
            d,
            &[
                b"Type",
                b"Parent",
                b"MediaBox",
                b"Rotate",
                b"Contents",
                b"Resources",
            ],
        )?;
        let geometry = pdf::page_geometry(page);
        let mb = pdf_get(d.get(b"MediaBox").and_then(Object::as_array))?;
        if !matches_numbers(mb, &geometry.media_box)? {
            return Err(invalid(format!(
                "PDF page box differs from approved geometry on page {}",
                i + 1
            )));
        }
        if pdf_rotation(&doc, d)? != i64::from(geometry.rotation) {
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
        let ops = pdf_get(Content::decode_strict(&content.content))?.operations;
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
        if !matches_numbers(&cm.operands, &geometry.matrix)? {
            return Err(invalid(format!(
                "PDF placement matrix differs on page {}",
                i + 1
            )));
        }
        let (w, h) = (page.width, page.height);
        let resources = pdf_get(d.get(b"Resources").and_then(Object::as_dict))?;
        exact_keys(resources, &[b"XObject"])?;
        let objects = pdf_get(resources.get(b"XObject").and_then(Object::as_dict))?;
        exact_keys(objects, &[b"Scan"])?;
        let scan = dictionary_stream(&doc, objects, b"Scan")?;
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
                || name(b"ColorSpace")? != b"DeviceRGB"
                || number(b"Width")? != i64::from(w)
                || number(b"Height")? != i64::from(h)
                || number(b"BitsPerComponent")? != 8
            {
                return Err(invalid("invalid PDF JPEG image layout"));
            }
            verify_jpeg(&scan.content, &expected)?;
            lossless = false;
            continue;
        }
        let (rgb, alpha) = pdf_channels(&expected);
        check_stream(scan, w, h, page.bit_depth, b"DeviceRGB", &rgb)?;
        if page.has_alpha {
            let mask = dictionary_stream(&doc, &scan.dict, b"SMask")?;
            if mask.dict.has(b"SMask") {
                return Err(invalid("unexpected nested PDF alpha mask"));
            }
            check_stream(mask, w, h, page.bit_depth, b"DeviceGray", &alpha)?;
        } else if scan.dict.has(b"SMask") {
            return Err(invalid("unexpected PDF alpha mask"));
        }
    }
    Ok(lossless)
}
