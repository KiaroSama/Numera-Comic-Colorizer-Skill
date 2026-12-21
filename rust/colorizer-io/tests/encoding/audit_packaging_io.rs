use super::{encode_fixture, rar};
use crate::{ExportFormat, ExportSpec, ImportOptions, InputSpec, import_project, verify_package};
use colorizer_ir::{ColorizerError, Project, WorkRoot, load_project};
use image::{DynamicImage, ImageFormat};
use lopdf::{Document, Object};
use pdf_writer::{Content, Finish, Pdf, Rect, Ref};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};

fn png() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(8, 8)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for &(name, data) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn assert_unsupported(input: &InputSpec, root: &WorkRoot, names: &str) {
    let error = import_project(input, &ImportOptions::default(), root).unwrap_err();
    assert!(
        matches!(error, ColorizerError::UnsupportedInput(ref details) if details == &format!("unsupported candidate page file(s): {names}")),
        "{error}"
    );
    assert!(!root.path().join("project.json").exists());
}

#[test]
fn mixed_cbz_names_all_unsupported_pages_in_order() {
    let temp = tempfile::tempdir().unwrap();
    let book = temp.path().join("mixed.cbz");
    zip(
        &book,
        &[
            ("page-3.avif", b""),
            ("page-1.png", &png()),
            ("nested/page-2.gif", b""),
        ],
    );
    let root = WorkRoot::create(temp.path()).unwrap();
    assert_unsupported(
        &InputSpec::Cbz(book),
        &root,
        "nested/page-2.gif, page-3.avif",
    );
}

#[test]
fn partial_import_records_omissions_and_reading_direction() {
    let temp = tempfile::tempdir().unwrap();
    let book = temp.path().join("mixed.cbz");
    zip(
        &book,
        &[
            ("page-3.avif", b""),
            ("page-1.png", &png()),
            ("page-2.gif", b""),
        ],
    );
    let root = WorkRoot::create(temp.path()).unwrap();
    let project = import_project(
        &InputSpec::Cbz(book),
        &ImportOptions {
            allow_partial_import: true,
            reading_direction: crate::ReadingDirection::RightToLeft,
            ..ImportOptions::default()
        },
        &root,
    )
    .unwrap();
    assert_eq!(project.source_spec.page_count, 1);
    let saved = load_project(&root).unwrap();
    assert_eq!(saved.reading_direction.as_deref(), Some("right-to-left"));
    assert_eq!(saved.omitted_input_entries, ["page-2.gif", "page-3.avif"]);
}

#[test]
fn mixed_cbr_rejects_bmp() {
    let temp = tempfile::tempdir().unwrap();
    let book = temp.path().join("mixed.cbr");
    fs::write(
        &book,
        rar::build_rar4(&[("page-1.png", &png()), ("page-2.bmp", &[0])]),
    )
    .unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    assert_unsupported(&InputSpec::Cbr(book), &root, "page-2.bmp");
}

#[test]
fn mixed_folder_rejects_gif() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("chapter");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("page-1.png"), png()).unwrap();
    fs::write(folder.join("page-2.gif"), b"").unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    assert_unsupported(&InputSpec::Folder(folder), &root, "page-2.gif");
}

#[test]
fn reg_nested_import_reports_skipped_directory_without_recursion() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("chapter");
    fs::create_dir_all(source.join("pages")).unwrap();
    fs::create_dir_all(source.join("__MACOSX")).unwrap();
    fs::write(source.join("01.png"), png()).unwrap();
    fs::write(source.join("pages/02.png"), png()).unwrap();
    let root = WorkRoot::create(source.join("output")).unwrap();
    let project =
        import_project(&InputSpec::Folder(source), &ImportOptions::default(), &root).unwrap();
    assert_eq!(project.pages.len(), 1);
    assert_eq!(project.omitted_input_entries, ["pages/"]);
    let nested = tmp.path().join("nested-only");
    fs::create_dir_all(nested.join("pages")).unwrap();
    fs::write(nested.join("pages/01.png"), png()).unwrap();
    let root = WorkRoot::create(tmp.path().join("nested-work")).unwrap();
    let error =
        import_project(&InputSpec::Folder(nested), &ImportOptions::default(), &root).unwrap_err();
    assert!(error.to_string().contains("pages/"));
    assert!(!root.path().join("project.json").exists());
}

#[test]
fn book_metadata_is_not_imported_as_pages() {
    let temp = tempfile::tempdir().unwrap();
    let files: &[(&str, &[u8])] = &[
        ("page-1.png", &png()),
        ("ComicInfo.xml", b""),
        (".DS_Store", b""),
        ("Thumbs.db", b""),
        ("__MACOSX/ignored.gif", b""),
        ("__MACOSX/ignored.png", b""),
        ("notes.txt", b""),
        ("META-INF/ignored.bmp", b""),
        ("mimetype", b""),
    ];
    let book = temp.path().join("metadata.cbz");
    zip(&book, files);
    let folder = temp.path().join("chapter");
    for &(name, data) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    for (i, input) in [InputSpec::Cbz(book), InputSpec::Folder(folder)]
        .iter()
        .enumerate()
    {
        let root = WorkRoot::create(temp.path().join(i.to_string())).unwrap();
        let project = import_project(input, &ImportOptions::default(), &root).unwrap();
        assert_eq!(project.source_spec.page_count, 1);
        assert_eq!(project.pages[0].display_name, "page-1.png");
    }
}

fn input_pdf(path: &Path, media_box: [f32; 4], rotation: i32) {
    let [x, y, right, top] = media_box;
    let (mut pdf, [catalog, tree, page, content]) = (Pdf::new(), [1, 2, 3, 4].map(Ref::new));
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree).kids([page]).count(1);
    pdf.page(page)
        .parent(tree)
        .media_box(Rect::new(x, y, right, top))
        .rotate(rotation)
        .contents(content)
        .resources()
        .finish();
    let mut art = Content::new();
    art.set_fill_rgb(0.1, 0.4, 0.8)
        .rect(x, y, right - x, top - y)
        .fill_nonzero();
    art.set_fill_rgb(0.9, 0.1, 0.3)
        .rect(x, y, 18.0, 27.0)
        .fill_nonzero();
    pdf.stream(content, &art.finish());
    fs::write(path, pdf.finish()).unwrap();
}

fn pdf_export(input: &Path, target: &Path, root: &WorkRoot, pdf_dpi: f32) -> Project {
    let project = import_project(
        &InputSpec::Pdf(input.into()),
        &ImportOptions {
            pdf_dpi,
            ..ImportOptions::default()
        },
        root,
    )
    .unwrap();
    let report =
        encode_fixture(&project, root, &ExportSpec::new(ExportFormat::Pdf, target)).unwrap();
    assert!(report.lossless_verified);
    project
}

fn media_box(pdf: &Document) -> Vec<f32> {
    let id = pdf.page_iter().next().unwrap();
    pdf.get_dictionary(id)
        .unwrap()
        .get(b"MediaBox")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_float().unwrap())
        .collect()
}

#[test]
fn pdf_paper_size_is_independent_of_import_dpi() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    let expected = [0.0, 0.0, 72.0, 108.0];
    input_pdf(&input, expected, 0);
    for dpi in [72, 144, 300] {
        let root = WorkRoot::create(temp.path().join(dpi.to_string())).unwrap();
        let target = temp.path().join(format!("out-{dpi}.pdf"));
        let project = pdf_export(&input, &target, &root, dpi as f32);
        assert_eq!(
            project.pages[0].pdf_transform.as_ref().unwrap().dpi,
            dpi as f32
        );
        assert_eq!(media_box(&Document::load(&target).unwrap()), expected);
    }
}

#[test]
fn pdf_round_trip_preserves_nonzero_origin_and_upright_pixels() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    let expected = [10.0, 20.0, 82.0, 128.0];
    for rotation in [0, 90, 180, 270] {
        input_pdf(&input, expected, rotation);
        let root = WorkRoot::create(temp.path().join(format!("source-{rotation}"))).unwrap();
        let target = temp.path().join(format!("out-{rotation}.pdf"));
        let source = pdf_export(&input, &target, &root, 144.0);
        let pdf = Document::load(&target).unwrap();
        let id = pdf.page_iter().next().unwrap();
        let dict = pdf.get_dictionary(id).unwrap();
        assert_eq!(
            dict.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0),
            i64::from(rotation)
        );
        assert_eq!(media_box(&pdf), expected);
        let destination =
            WorkRoot::create(temp.path().join(format!("round-trip-{rotation}"))).unwrap();
        let reimport = import_project(
            &InputSpec::Pdf(target),
            &ImportOptions::default(),
            &destination,
        )
        .unwrap();
        let pixels = |p: &Project, r: &WorkRoot| {
            image::open(r.resolve(&p.pages[0].canonical_relpath).unwrap())
                .unwrap()
                .to_rgba8()
        };
        assert!(
            pixels(&source, &root) == pixels(&reimport, &destination),
            "raster differs after round-trip at {rotation} degrees"
        );
    }
}

#[test]
fn package_rejects_geometry_only_tampering() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    let target = temp.path().join("out.pdf");
    input_pdf(&input, [10.0, 20.0, 82.0, 128.0], 90);
    let root = WorkRoot::create(temp.path()).unwrap();
    let project = pdf_export(&input, &target, &root, 144.0);
    for (name, diagnostic) in [
        ("box", "page box"),
        ("matrix", "placement matrix"),
        ("rotation", "rotation"),
    ] {
        let mut doc = Document::load(&target).unwrap();
        let id = doc.page_iter().next().unwrap();
        match name {
            "box" => {
                doc.get_dictionary_mut(id).unwrap().set(
                    "MediaBox",
                    vec![11.into(), 20.into(), 83.into(), 128.into()],
                );
            }
            "matrix" => {
                let mut content = doc.get_and_decode_page_content(id).unwrap();
                let cm = content
                    .operations
                    .iter_mut()
                    .find(|op| op.operator == "cm")
                    .unwrap();
                cm.operands[4] = (cm.operands[4].as_float().unwrap() + 1.0).into();
                doc.change_page_content(id, content.encode().unwrap())
                    .unwrap();
            }
            _ => doc.get_dictionary_mut(id).unwrap().set("Rotate", 180),
        }
        let tampered = temp.path().join(format!("tampered-{name}.pdf"));
        doc.save(&tampered).unwrap();
        let error = verify_package(&project, &root, &tampered).unwrap_err();
        assert!(error.to_string().contains(diagnostic), "{error}");
    }
}

#[test]
fn abandoned_import_lock_allows_retry_and_committed_project_cannot_be_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("page.png");
    fs::write(&input, png()).unwrap();
    let input = InputSpec::SingleImage(input);
    fs::File::create(root.path().join(".import.lock")).unwrap();
    let abandoned = root.path().join("import-AbC123");
    fs::create_dir_all(abandoned.join("originals")).unwrap();
    fs::create_dir_all(abandoned.join("source")).unwrap();
    fs::write(abandoned.join("originals/00001.bin"), b"old staging bytes").unwrap();
    fs::hard_link(
        abandoned.join("originals/00001.bin"),
        root.path().join("originals/00001.bin"),
    )
    .unwrap();
    fs::write(abandoned.join("source/p00001.png"), b"incomplete page").unwrap();
    let project = import_project(&input, &ImportOptions::default(), &root).unwrap();
    assert!(!abandoned.exists());
    assert!(!root.path().join(".import.state.json").exists());
    let manifest = root.path().join("project.json");
    let bytes = fs::read(&manifest).unwrap();
    assert!(
        matches!(import_project(&input, &ImportOptions::default(), &root), Err(ColorizerError::Conflict(ref reason)) if reason.contains("project.json"))
    );
    assert_eq!(fs::read(manifest).unwrap(), bytes);
    assert_eq!(load_project(&root).unwrap(), project);
}

#[test]
fn reg_import_owner_preserves_markerless_unpromoted_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path().join("work")).unwrap();
    let input = tmp.path().join("page.png");
    fs::write(&input, png()).unwrap();
    let abandoned = root.path().join("import-ABC123");
    fs::create_dir_all(abandoned.join("originals")).unwrap();
    fs::create_dir_all(abandoned.join("source")).unwrap();
    let original = abandoned.join("originals/00001.bin");
    let canonical = abandoned.join("source/p00001.png");
    fs::write(&original, b"independent original").unwrap();
    fs::write(&canonical, b"independent canonical").unwrap();
    import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    assert_eq!(fs::read(original).unwrap(), b"independent original");
    assert_eq!(fs::read(canonical).unwrap(), b"independent canonical");
}

#[test]
fn retry_cleans_recorded_partial_staging_without_removing_unrelated_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("page.png");
    fs::write(&input, png()).unwrap();
    let input = InputSpec::SingleImage(input);
    let staged = root.path().join(".import.stage/source");
    fs::create_dir_all(&staged).unwrap();
    fs::write(staged.join("p00001.png"), b"unfinished").unwrap();
    fs::hard_link(
        staged.join("p00001.png"),
        root.path().join("source/p00001.png"),
    )
    .unwrap();
    fs::write(
        root.path().join(".import.state.json"),
        br#"{"version":1,"stage":".import.stage"}"#,
    )
    .unwrap();

    let unrelated = root.path().join("source/notes.txt");
    fs::write(&unrelated, b"keep me").unwrap();
    assert!(matches!(
        import_project(&input, &ImportOptions::default(), &root),
        Err(ColorizerError::Conflict(_))
    ));
    assert_eq!(fs::read(&unrelated).unwrap(), b"keep me");
    assert!(!staged.exists());
    assert!(!root.path().join("source/p00001.png").exists());
    fs::remove_file(unrelated).unwrap();
    import_project(&input, &ImportOptions::default(), &root).unwrap();
    assert!(!root.path().join(".import.state.json").exists());
}

#[test]
fn a_live_import_lock_blocks_retries_without_writing_a_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let input = temp.path().join("page.png");
    fs::write(&input, png()).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(root.path().join(".import.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let result = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    );
    assert!(
        matches!(result, Err(ColorizerError::Conflict(ref reason)) if reason == "import already in progress"),
        "{result:?}"
    );
    assert!(!root.path().join("project.json").exists());
}

#[test]
fn interrupted_published_import_retires_only_its_staging_and_keeps_the_project() {
    for (manifest_present, staging_present) in [(true, true), (false, true), (true, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(tmp.path().join("work")).unwrap();
        let input = tmp.path().join("page.png");
        fs::write(&input, png()).unwrap();
        let input = InputSpec::SingleImage(input);
        let project = import_project(&input, &ImportOptions::default(), &root).unwrap();
        let manifest = root.path().join("project.json");
        let original_manifest = fs::read_to_string(&manifest).unwrap();
        let state = root.path().join(".import.state.json");
        let stage = root.path().join(".import.stage");
        fs::write(&state, br#"{"version":1,"stage":".import.stage"}"#).unwrap();
        let files = [
            &project.pages[0].original_relpath,
            &project.pages[0].canonical_relpath,
        ];
        if staging_present {
            for file in files {
                let stored = root.resolve(file).unwrap();
                let link = stage.join(file.as_str());
                fs::create_dir_all(link.parent().unwrap()).unwrap();
                fs::hard_link(stored, link).unwrap();
            }
        }
        if !manifest_present {
            let digest = colorizer_ir::Sha256Digest::from_bytes(original_manifest.as_bytes());
            let intent = format!(
                r#"{{"previous_sha256":null,"next_sha256":"{digest}","next":{original_manifest}}}"#
            );
            fs::write(root.path().join("project.intent.json"), intent).unwrap();
            fs::remove_file(&manifest).unwrap();
        }
        for _ in 0..2 {
            assert!(matches!(
                import_project(&input, &ImportOptions::default(), &root),
                Err(ColorizerError::Conflict(ref reason)) if reason.contains("project.json")
            ));
            assert!(!state.exists() && !stage.exists());
            assert_eq!(fs::read_to_string(&manifest).unwrap(), original_manifest);
            assert_eq!(load_project(&root).unwrap(), project);
        }
    }
}

#[test]
fn existing_project_preserves_unrecorded_staging_and_invalid_records() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path().join("work")).unwrap();
    let input = tmp.path().join("page.png");
    fs::write(&input, png()).unwrap();
    let input = InputSpec::SingleImage(input);
    let project = import_project(&input, &ImportOptions::default(), &root).unwrap();
    let stage = root.path().join(".import.stage");
    let state = root.path().join(".import.state.json");
    fs::create_dir(&stage).unwrap();
    let sentinel = stage.join("unrelated.txt");
    fs::write(&sentinel, b"keep").unwrap();
    for record in [None, Some(b"unknown record".as_slice())] {
        if let Some(bytes) = record {
            fs::write(&state, bytes).unwrap();
        }
        assert!(import_project(&input, &ImportOptions::default(), &root).is_err());
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep");
        assert_eq!(fs::read(&state).ok().as_deref(), record);
        assert_eq!(load_project(&root).unwrap(), project);
    }
}

#[test]
fn interrupted_import_preserves_independent_equal_files_and_unexpected_staged_entries() {
    for published in [false, true] {
        for sentinel in [None, Some("notes.txt"), Some("originals/notes.txt")] {
            let tmp = tempfile::tempdir().unwrap();
            let root = WorkRoot::create(tmp.path().join("work")).unwrap();
            let input = tmp.path().join("page.png");
            fs::write(&input, png()).unwrap();
            let input = InputSpec::SingleImage(input);
            if published {
                import_project(&input, &ImportOptions::default(), &root).unwrap();
            }
            let stage = root.path().join(".import.stage");
            fs::create_dir_all(stage.join("originals")).unwrap();
            let state = root.path().join(".import.state.json");
            fs::write(&state, br#"{"version":1,"stage":".import.stage"}"#).unwrap();
            let original = root.path().join("originals/00001.bin");
            let staged = stage.join("originals/00001.bin");
            if !published {
                fs::write(&original, png()).unwrap();
            }
            if let Some(name) = sentinel {
                fs::hard_link(&original, &staged).unwrap();
                fs::write(stage.join(name), b"private note").unwrap();
            } else {
                // Same bytes, separately created files. Neither proves ownership of the other.
                fs::copy(&original, &staged).unwrap();
            }
            assert!(import_project(&input, &ImportOptions::default(), &root).is_err());
            assert_eq!(fs::read(&original).unwrap(), png());
            if published || sentinel.is_some() {
                assert!(state.exists());
                assert!(staged.exists());
            }
            if let Some(name) = sentinel {
                assert_eq!(fs::read(stage.join(name)).unwrap(), b"private note");
            }
        }
    }
}
