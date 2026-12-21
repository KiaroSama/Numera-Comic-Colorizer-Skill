#[path = "../support/sidecars.rs"]
mod sidecars;
use super::{encode_fixture, rar};
use crate::{ExportFormat, ExportSpec, ImportOptions, InputSpec, import_project, verify_package};
use colorizer_ir::{
    ColorizerError, PDF_GEOMETRY_VERSION, Project, WorkRoot, commit_project, load_project,
};
use image::{DynamicImage, ImageFormat};
use lopdf::{Document, Object};
use pdf_writer::{Content, Finish, Pdf, Rect, Ref};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::Path,
};

const COMIC_INFO: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <!-- <Title>Incorrect</Title> -->
  <Title>A &amp; B &#x2605;</Title><Series><![CDATA[Series <One>]]></Series><Number>2.5</Number>
  <Volume>7</Volume><Summary>A &lt; B &apos;C&apos; &quot;D&quot;</Summary>
  <Writer>Writer</Writer><Penciller>Penciller</Penciller><Colorist>Colorist</Colorist>
  <PageCount>99</PageCount><LanguageISO>ja</LanguageISO><BlackAndWhite>Yes</BlackAndWhite>
  <Manga>YesAndRightToLeft</Manga>
</ComicInfo>"#;

fn source_pdf(path: &Path, origin: (f32, f32), rotation: i32, inherited: bool, cropped: bool) {
    let (x, y) = origin;
    let (x0, y0, x1, y1) = (x + 18.0, y + 27.0, x + 90.0, y + 135.0);
    let crop = Rect::new(x0, y0, x1, y1);
    let mut pdf = Pdf::new();
    let [catalog, tree, page, content] = [1, 2, 3, 4].map(Ref::new);
    pdf.catalog(catalog).pages(tree);
    let mut tree_node = pdf.pages(tree);
    tree_node.kids([page]).count(1);
    if inherited {
        tree_node.media_box(Rect::new(x, y, x + 144.0, y + 216.0));
        if cropped {
            tree_node.pair(pdf_writer::Name(b"CropBox"), crop);
        }
        tree_node.pair(pdf_writer::Name(b"Rotate"), rotation);
    }
    tree_node.finish();
    let mut page_node = pdf.page(page);
    page_node
        .parent(tree)
        .contents(content)
        .resources()
        .finish();
    if !inherited {
        page_node
            .media_box(Rect::new(x, y, x + 144.0, y + 216.0))
            .rotate(rotation);
        if cropped {
            page_node.crop_box(crop);
        }
    }
    page_node.finish();
    let mut art = Content::new();
    art.set_fill_rgb(0.0, 0.0, 1.0)
        .rect(x, y, 144.0, 216.0)
        .fill_nonzero()
        .set_fill_rgb(1.0, 0.0, 0.0)
        .rect(x0, y0, 18.0, 18.0)
        .fill_nonzero();
    pdf.stream(content, &art.finish());
    fs::write(path, pdf.finish()).unwrap();
}

fn import_pdf(path: &Path, dpi: f32, root: &WorkRoot) -> Project {
    import_project(
        &InputSpec::Pdf(path.into()),
        &ImportOptions {
            pdf_dpi: dpi,
            ..ImportOptions::default()
        },
        root,
    )
    .unwrap()
}

#[test]
fn cropped_pdf_round_trip_keeps_size_and_corner() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    for (i, (origin, rotation, inherited, dpi, dimensions, red_corner)) in [
        ((0.0, 0.0), 0, false, 144.0, (144, 216), 2),
        ((-33.0, 12.0), 90, true, 72.0, (108, 72), 0),
        ((-33.0, 12.0), 180, false, 144.0, (144, 216), 1),
        // Hayro truncates the f32-scaled width at 300 DPI.
        ((-33.0, 12.0), 270, true, 300.0, (449, 300), 3),
    ]
    .into_iter()
    .enumerate()
    {
        source_pdf(&input, origin, rotation, inherited, true);
        let root = WorkRoot::create(temp.path().join(format!("input-{i}"))).unwrap();
        let source = import_pdf(&input, dpi, &root);
        let output = temp.path().join(format!("output-{i}.pdf"));
        let report =
            encode_fixture(&source, &root, &ExportSpec::new(ExportFormat::Pdf, &output)).unwrap();
        assert!(report.lossless_verified);
        let again = WorkRoot::create(temp.path().join(format!("again-{i}"))).unwrap();
        let copy = import_pdf(&output, dpi, &again);
        let [x, y] = [origin.0, origin.1];
        for (project, work) in [(&source, &root), (&copy, &again)] {
            let page = &project.pages[0];
            assert_eq!(
                (page.width, page.height),
                dimensions,
                "rotation: {rotation}"
            );
            let transform = page.pdf_transform.as_ref().unwrap();
            assert_eq!(transform.media_box, [x, y, x + 144.0, y + 216.0]);
            assert_eq!(
                transform.crop_box,
                Some([x + 18.0, y + 27.0, x + 90.0, y + 135.0])
            );
            assert_eq!(transform.rotation_deg, rotation as u16);
            let (width_pt, height_pt) = transform.effective_display_size_pt();
            assert_eq!(transform.scale_x, page.width as f32 / width_pt);
            assert_eq!(transform.scale_y, page.height as f32 / height_pt);
            let raster = image::open(work.resolve(&page.canonical_relpath).unwrap())
                .unwrap()
                .to_rgba8();
            let (w, h) = dimensions;
            for (corner, (x, y)) in [(3, 3), (w - 4, 3), (3, h - 4), (w - 4, h - 4)]
                .into_iter()
                .enumerate()
            {
                let expected = if corner == red_corner {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                assert_eq!(raster.get_pixel(x, y).0, expected, "rotation: {rotation}");
            }
        }
    }
}

#[test]
fn pdf_verifier_rejects_changed_crop_or_scale_with_same_image() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, (0.0, 0.0), 0, true, true);
    let project = import_pdf(&input, 144.0, &root);
    let output = temp.path().join("output.pdf");
    encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Pdf, &output),
    )
    .unwrap();
    for change_crop in [true, false] {
        let mut doc = Document::load(&output).unwrap();
        let page = doc.get_pages()[&1];
        if change_crop {
            let dict = doc.get_dictionary_mut(page).unwrap();
            let parent = dict.get(b"Parent").unwrap().as_reference().unwrap();
            dict.remove(b"CropBox");
            doc.get_dictionary_mut(parent).unwrap().set(
                "CropBox",
                Object::Array([19, 27, 90, 135].map(Object::from).to_vec()),
            );
        } else {
            let mut content = doc.get_and_decode_page_content(page).unwrap();
            let matrix = content
                .operations
                .iter_mut()
                .find(|op| op.operator == "cm")
                .unwrap();
            matrix.operands[0] = (matrix.operands[0].as_float().unwrap() + 1.0).into();
            doc.change_page_content(page, content.encode().unwrap())
                .unwrap();
        }
        let path = temp.path().join(format!("modified-{change_crop}.pdf"));
        doc.save(&path).unwrap();
        let error = verify_package(&project, &root, &path).unwrap_err();
        let expected = if change_crop { "crop box" } else { "placement" };
        assert!(error.to_string().contains(expected), "{error}");
    }
}

fn save_legacy_pdf_project(root: &WorkRoot, mut project: Project) -> Project {
    for page in &mut project.pages {
        let transform = page.pdf_transform.as_mut().unwrap();
        assert_eq!(transform.geometry_version, PDF_GEOMETRY_VERSION);
        transform.geometry_version = 0;
    }
    assert!(matches!(
        commit_project(root, &project),
        Err(ColorizerError::Conflict(_))
    ));
    // Recreate an initial legacy record only in this disposable fixture workspace.
    fs::remove_file(root.path().join("project.json")).unwrap();
    project.revision = 0;
    commit_project(root, &project).unwrap();
    let saved = fs::read_to_string(root.path().join("project.json")).unwrap();
    assert!(!saved.contains("\"geometry_version\""));
    let saved = load_project(root).unwrap();
    assert!(
        saved
            .pages
            .iter()
            .all(|page| page.pdf_transform.as_ref().unwrap().geometry_version == 0)
    );
    saved
}

fn assert_legacy_pdf_reimport(error: ColorizerError, cause: &str) {
    assert!(matches!(&error, ColorizerError::Validation(_)), "{error}");
    let message = error.to_string();
    assert!(
        message.contains(cause) && message.contains("reimport"),
        "{error}"
    );
}

#[test]
fn legacy_cropped_pdf_refuses_export_and_package_verification() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    for inherited in [false, true] {
        source_pdf(&input, (0.0, 0.0), 0, inherited, true);
        let root = WorkRoot::create(temp.path().join(format!("work-{inherited}"))).unwrap();
        let mut pre_fix = import_pdf(&input, 144.0, &root);
        let stretched = temp.path().join(format!("stretched-{inherited}.pdf"));
        // Recreate the old placement: the cropped raster fills the entire media box.
        pre_fix.pages[0].pdf_transform.as_mut().unwrap().crop_box = None;
        encode_fixture(
            &pre_fix,
            &root,
            &ExportSpec::new(ExportFormat::Pdf, &stretched),
        )
        .unwrap();
        let legacy = save_legacy_pdf_project(&root, pre_fix);
        let output = temp.path().join(format!("blocked-{inherited}.pdf"));
        let spec = ExportSpec::new(ExportFormat::Pdf, &output);
        assert_legacy_pdf_reimport(
            encode_fixture(&legacy, &root, &spec).unwrap_err(),
            "/CropBox",
        );
        assert!(!output.exists());
        assert_legacy_pdf_reimport(
            verify_package(&legacy, &root, &stretched).unwrap_err(),
            "/CropBox",
        );
    }
}

#[test]
fn legacy_uncropped_pdf_exports_and_verifies_losslessly() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, (-33.0, 12.0), 90, true, false);
    let project = import_pdf(&input, 72.0, &root);
    let legacy = save_legacy_pdf_project(&root, project);
    let output = temp.path().join("output.pdf");
    let spec = ExportSpec::new(ExportFormat::Pdf, &output);
    let exported = encode_fixture(&legacy, &root, &spec).unwrap();
    let verified = verify_package(&legacy, &root, &output).unwrap();
    assert!(exported.lossless_verified);
    assert!(verified.lossless_verified);
}

#[test]
fn unversioned_pdf_with_recorded_crop_requires_matching_geometry() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, (-33.0, 12.0), 90, true, true);
    let project = import_pdf(&input, 72.0, &root);
    let legacy = save_legacy_pdf_project(&root, project);
    let output = temp.path().join("output.pdf");
    let spec = ExportSpec::new(ExportFormat::Pdf, &output);
    let exported = encode_fixture(&legacy, &root, &spec).unwrap();
    let verified = verify_package(&legacy, &root, &output).unwrap();
    assert!(exported.lossless_verified);
    assert!(verified.lossless_verified);

    let blocked = ExportSpec::new(ExportFormat::Pdf, temp.path().join("blocked.pdf"));
    let original = legacy.pages[0].pdf_transform.as_ref().unwrap();
    let mut media = original.clone();
    media.media_box[0] -= 1.0;
    let mut rotation = original.clone();
    rotation.rotation_deg = 0;
    let mut crop = original.clone();
    crop.crop_box.as_mut().unwrap()[0] += 1.0;
    let mut mismatch = legacy;
    for transform in [media, rotation, crop] {
        mismatch.pages[0].pdf_transform = Some(transform);
        let cause = "legacy PDF geometry mismatch";
        let export_error = encode_fixture(&mismatch, &root, &blocked).unwrap_err();
        let verify_error = verify_package(&mismatch, &root, &output).unwrap_err();
        assert_legacy_pdf_reimport(export_error, cause);
        assert_legacy_pdf_reimport(verify_error, cause);
    }
}

#[test]
fn legacy_pdf_missing_or_unreadable_original_requires_reimport() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, (0.0, 0.0), 0, false, false);
    let project = import_pdf(&input, 72.0, &root);
    let package = temp.path().join("package.pdf");
    encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Pdf, &package),
    )
    .unwrap();
    let legacy = save_legacy_pdf_project(&root, project);
    let original = root.resolve(&legacy.pages[0].original_relpath).unwrap();
    let saved = fs::read(&original).unwrap();
    let previous = fs::read(&package).unwrap();
    fs::remove_file(&original).unwrap();
    let output = temp.path().join("blocked.pdf");
    let spec = ExportSpec::new(ExportFormat::Pdf, &output);
    let cause = "retained original PDF is missing or unreadable";
    for replace_with_directory in [false, true] {
        if replace_with_directory {
            fs::create_dir(&original).unwrap();
        }
        for error in [
            encode_fixture(&legacy, &root, &spec).unwrap_err(),
            verify_package(&legacy, &root, &package).unwrap_err(),
        ] {
            if replace_with_directory {
                assert!(matches!(&error, ColorizerError::InvalidPath(_)), "{error}");
            } else {
                assert!(
                    matches!(&error, ColorizerError::MissingArtifact(_)),
                    "{error}"
                );
            }
            let message = error.to_string();
            assert!(
                message.contains(cause) && message.contains("reimport"),
                "{error}"
            );
        }
        assert!(!output.exists());
        assert_eq!(fs::read(&package).unwrap(), previous);
    }
    fs::remove_dir(&original).unwrap();
    fs::write(&original, b"changed original").unwrap();
    for error in [
        encode_fixture(&legacy, &root, &spec).unwrap_err(),
        verify_package(&legacy, &root, &package).unwrap_err(),
    ] {
        assert!(matches!(error, ColorizerError::DigestMismatch(_)));
    }
    assert!(!output.exists());
    assert_eq!(fs::read(&package).unwrap(), previous);
    fs::write(&original, saved).unwrap();
    assert!(
        verify_package(&legacy, &root, &package)
            .unwrap()
            .lossless_verified
    );
    assert!(
        encode_fixture(&legacy, &root, &spec)
            .unwrap()
            .lossless_verified
    );
    assert!(
        verify_package(&legacy, &root, &output)
            .unwrap()
            .lossless_verified
    );
}

fn chapter_files() -> Vec<(&'static str, Vec<u8>)> {
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0])))
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    vec![
        ("001.png", png.into_inner()),
        ("COMICINFO.XML", COMIC_INFO.as_bytes().to_vec()),
    ]
}

fn write_zip(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn comic_info_round_trip_with_reading_direction() {
    let temp = tempfile::tempdir().unwrap();
    let files = chapter_files();
    let cbz = temp.path().join("source.cbz");
    write_zip(&cbz, &files);
    let cbr = temp.path().join("source.cbr");
    let rar_files: Vec<_> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    fs::write(&cbr, rar::build_rar4(&rar_files)).unwrap();
    let folder = temp.path().join("chapter");
    fs::create_dir(&folder).unwrap();
    for (name, bytes) in files {
        fs::write(folder.join(name), bytes).unwrap();
    }
    for (i, input) in [
        InputSpec::Cbz(cbz),
        InputSpec::Cbr(cbr),
        InputSpec::Folder(folder),
    ]
    .iter()
    .enumerate()
    {
        let root = WorkRoot::create(temp.path().join(format!("root-{i}"))).unwrap();
        let project = import_project(input, &ImportOptions::default(), &root).unwrap();
        assert_eq!(project.reading_direction.as_deref(), Some("right-to-left"));
        let metadata = project.source_spec.chapter_metadata.as_ref().unwrap();
        assert_eq!(metadata.title.as_deref(), Some("A & B ★"));
        assert_eq!(metadata.series.as_deref(), Some("Series <One>"));
        assert_eq!(metadata.number.as_deref(), Some("2.5"));
        assert_eq!(
            &load_project(&root).unwrap().source_spec,
            &project.source_spec
        );
        let output = temp.path().join(format!("output-{i}.cbz"));
        encode_fixture(
            &project,
            &root,
            &ExportSpec::new(ExportFormat::Cbz, &output),
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(&output).unwrap()).unwrap();
        assert_eq!(zip.len(), 2);
        let mut actual = String::new();
        zip.by_name("ComicInfo.xml")
            .unwrap()
            .read_to_string(&mut actual)
            .unwrap();
        for field in [
            "<Title>A &amp; B ★</Title>",
            "<Series>Series &lt;One&gt;</Series>",
            "<Number>2.5</Number>",
            "<Volume>7</Volume>",
            "<Summary>A &lt; B &apos;C&apos; &quot;D&quot;</Summary>",
            "<Writer>Writer</Writer>",
            "<Penciller>Penciller</Penciller>",
            "<Colorist>Colorist</Colorist>",
            "<LanguageISO>ja</LanguageISO>",
            "<Manga>YesAndRightToLeft</Manga>",
            "<BlackAndWhite>No</BlackAndWhite>",
            "<PageCount>1</PageCount>",
        ] {
            assert!(actual.contains(field), "missing {field}: {actual}");
        }
        assert!(
            verify_package(&project, &root, &output)
                .unwrap()
                .lossless_verified
        );
    }
}

#[test]
fn explicit_direction_wins_and_tampered_comic_info_fails_verification() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.cbz");
    write_zip(&input, &chapter_files());
    let root = WorkRoot::create(temp.path()).unwrap();
    let project = import_project(
        &InputSpec::Cbz(input),
        &ImportOptions {
            reading_direction_explicit: true,
            ..ImportOptions::default()
        },
        &root,
    )
    .unwrap();
    assert_eq!(project.reading_direction.as_deref(), Some("left-to-right"));
    assert_eq!(
        project
            .source_spec
            .chapter_metadata
            .as_ref()
            .unwrap()
            .manga
            .as_deref(),
        Some("YesAndRightToLeft")
    );

    let output = temp.path().join("output.cbz");
    encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Cbz, &output),
    )
    .unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(&output).unwrap()).unwrap();
    let mut page = Vec::new();
    zip.by_name("page-00001.png")
        .unwrap()
        .read_to_end(&mut page)
        .unwrap();
    let mut xml = String::new();
    zip.by_name("ComicInfo.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("<Manga>Yes</Manga>"));
    let modified = temp.path().join("modified.cbz");
    for changed in [
        xml.replace("<PageCount>1", "<PageCount>2"),
        xml.replace("utf-8", "UTF-16"),
        xml.replace("version=\"1.0\"", "version=\"1.0\" version=\"1.0\""),
    ] {
        assert_ne!(changed, xml);
        write_zip(
            &modified,
            &[
                ("page-00001.png", page.clone()),
                ("ComicInfo.xml", changed.into_bytes()),
            ],
        );
        assert!(
            verify_package(&project, &root, &modified)
                .unwrap_err()
                .to_string()
                .contains("ComicInfo.xml")
        );
    }
    let missing = temp.path().join("missing.cbz");
    write_zip(&missing, &[("page-00001.png", page)]);
    assert!(verify_package(&project, &root, &missing).is_err());
}

#[test]
fn reg_comicinfo_size_preflights_escaped_metadata_before_page_encoding() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("chapter.cbz");
    write_zip(&input, &chapter_files());
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let mut project =
        import_project(&InputSpec::Cbz(input), &ImportOptions::default(), &root).unwrap();
    project
        .source_spec
        .chapter_metadata
        .as_mut()
        .unwrap()
        .summary = Some(String::new());
    let base = crate::metadata::export(&project).unwrap().unwrap().len();
    let remaining = crate::metadata::MAX_BYTES as usize - base;
    let summary = format!("{}{}", "&".repeat(remaining / 5), "x".repeat(remaining % 5));
    project
        .source_spec
        .chapter_metadata
        .as_mut()
        .unwrap()
        .summary = Some(summary.clone());
    assert_eq!(
        crate::metadata::export(&project).unwrap().unwrap().len(),
        crate::metadata::MAX_BYTES as usize
    );
    let exact = temp.path().join("exact.cbz");
    encode_fixture(&project, &root, &ExportSpec::new(ExportFormat::Cbz, exact)).unwrap();
    project
        .source_spec
        .chapter_metadata
        .as_mut()
        .unwrap()
        .summary = Some(summary + "&");
    let canonical = root.resolve(&project.pages[0].canonical_relpath).unwrap();
    let pixels = fs::read(&canonical).unwrap();
    fs::remove_file(&canonical).unwrap();
    let oversized = temp.path().join("oversize.cbz");
    let error = encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Cbz, &oversized),
    )
    .unwrap_err();
    assert!(error.to_string().contains("ComicInfo.xml"));
    assert!(!oversized.exists());
    assert!(!fs::read_dir(temp.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("colorizer-export-")
    }));
    fs::write(canonical, pixels).unwrap();
    for (format, name) in [
        (ExportFormat::PngDir, "pages"),
        (ExportFormat::Pdf, "reader.pdf"),
    ] {
        encode_fixture(
            &project,
            &root,
            &ExportSpec::new(format, temp.path().join(name)),
        )
        .unwrap();
    }
}

#[test]
fn comic_info_rejects_dtds_malformed_xml_and_oversized_members() {
    let temp = tempfile::tempdir().unwrap();
    let mut files = chapter_files();
    for (i, invalid_xml) in [
        b"<!DOCTYPE ComicInfo [<!ENTITY title SYSTEM 'file:///ignored'>]><ComicInfo><Title>&title;</Title></ComicInfo>".to_vec(),
        b"<ComicInfo><Title>&#0;</Title></ComicInfo>".to_vec(),
        b"<ComicInfo><Series>x</Title></ComicInfo>".to_vec(),
        vec![b' '; (256 << 10) + 1],
    ].into_iter().enumerate() {
        files[1].1 = invalid_xml;
        let path = temp.path().join(format!("invalid-{i}.cbz"));
        write_zip(&path, &files);
        let root = WorkRoot::create(temp.path().join(i.to_string())).unwrap();
        assert!(import_project(&InputSpec::Cbz(path), &ImportOptions::default(), &root).is_err());
        assert!(load_project(&root).is_err());
    }
}

#[test]
fn chapter_declaration_failure_allows_a_corrected_retry_in_each_container() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let folder = dir.join("chapter");
    fs::create_dir(&folder).unwrap();
    let cbz = dir.join("chapter.cbz");
    let cbr = dir.join("chapter.cbr");
    let specs = [
        InputSpec::Folder(folder.clone()),
        InputSpec::Cbz(cbz.clone()),
        InputSpec::Cbr(cbr.clone()),
    ];
    let roots = [0, 1, 2].map(|i| WorkRoot::create(dir.join(i.to_string())).unwrap());
    let mut files = chapter_files();
    for (valid, xml) in [
        (
            false,
            "<?xml version='1.0' encoding='utf-16'?><ComicInfo><Title>第１話</Title></ComicInfo>",
        ),
        (
            false,
            "<?xml standalone='yes'?><ComicInfo><Title>第１話</Title></ComicInfo>",
        ),
        (true, sidecars::CORRECTED),
    ] {
        files[1].1 = xml.as_bytes().to_vec();
        for (name, bytes) in &files {
            fs::write(folder.join(name), bytes).unwrap();
        }
        write_zip(&cbz, &files);
        let entries: Vec<_> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        fs::write(&cbr, rar::build_rar4(&entries)).unwrap();
        for (input, root) in specs.iter().zip(&roots) {
            let outcome = import_project(input, &ImportOptions::default(), root);
            if valid {
                let project = outcome.unwrap();
                assert_eq!(
                    project
                        .source_spec
                        .chapter_metadata
                        .unwrap()
                        .title
                        .as_deref(),
                    Some("第１話 & ★")
                );
                assert_eq!(project.reading_direction.as_deref(), Some("right-to-left"));
            } else {
                assert!(matches!(outcome, Err(e) if e.to_string().contains("ComicInfo.xml")));
                assert!(!root.path().join("project.json").exists());
                assert!(load_project(root).is_err());
            }
        }
    }
}

#[test]
fn invalid_declaration_variants_never_publish_a_project() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("chapter");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("001.png"), &chapter_files()[0].1).unwrap();
    let root = WorkRoot::create(temp.path().join("reader")).unwrap();
    for &xml in sidecars::REJECTED {
        fs::write(folder.join("ComicInfo.xml"), xml).unwrap();
        let result = import_project(
            &InputSpec::Folder(folder.clone()),
            &ImportOptions::default(),
            &root,
        );
        assert!(
            matches!(result, Err(e) if e.to_string().contains("ComicInfo.xml")),
            "{xml:?}"
        );
        assert!(load_project(&root).is_err());
    }
    fs::write(folder.join("ComicInfo.xml"), " \t\r\n").unwrap();
    let project =
        import_project(&InputSpec::Folder(folder), &ImportOptions::default(), &root).unwrap();
    assert!(project.source_spec.chapter_metadata.is_none());
}
