use colorizer_io::{
    ExportFormat, ExportQuality, ExportSpec, ImportOptions, InputSpec, export_preview,
    export_project, import_project, verify_package,
};
use colorizer_ir::{Project, ReviewLedger, ReviewMode, WorkRoot};
use colorizer_review::{
    QaPolicy, ReviewPass, build_review_pack, check_page, record_review, review_entry,
};
use image::{Rgba, RgbaImage};
use std::fs;

#[test]
fn preview_ignores_a_render_left_after_invalidation() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("page.png");
    RgbaImage::from_pixel(8, 8, Rgba([90, 90, 90, 255]))
        .save(&input)
        .unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let page = &project.pages[0];
    let rendered = root.path().join("rendered");
    fs::create_dir_all(&rendered).unwrap();
    RgbaImage::from_pixel(8, 8, Rgba([200, 80, 120, 255]))
        .save(rendered.join(format!("{}.png", page.page_id)))
        .unwrap();
    let preview = temp.path().join("preview");
    export_preview(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::PngDir, &preview),
    )
    .unwrap();
    assert_eq!(
        fs::read(preview.join("page-00001.png")).unwrap(),
        fs::read(root.resolve(&page.canonical_relpath).unwrap()).unwrap()
    );
}

fn review_passthrough(project: &Project, root: &WorkRoot) {
    let run_id = "fixture-review";
    let mut entries = Vec::new();
    for page in &project.pages {
        let report =
            check_page(project, root, &page.page_id, &QaPolicy::builtin().unwrap()).unwrap();
        assert!(report.clears_hard_gates());
        let pack = build_review_pack(project, root, &page.page_id, &report).unwrap();
        for item in &pack.items {
            entries.push(
                review_entry(
                    project,
                    root,
                    &page.page_id,
                    &ReviewPass {
                        run_id,
                        item_id: &item.item_id,
                        mode: ReviewMode::IndependentAgent,
                        worker_id: Some("fixture-reviewer"),
                    },
                )
                .unwrap(),
            );
        }
    }
    record_review(
        root,
        &ReviewLedger {
            schema_version: 1,
            run_id: run_id.into(),
            entries,
        },
    )
    .unwrap();
}

#[test]
fn reg_jpeg_passthrough_preserves_the_reviewed_pixels_across_decoder_upgrades() {
    use colorizer_ir::{Sha256Digest, commit_project};
    use std::io::Read;

    fn member(path: &std::path::Path, name: &str) -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    let original = include_bytes!("../../../tests/fixtures/rasters/split-green.jpg");
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("swatch.jpg");
    fs::write(&input, original).unwrap();
    let fresh = WorkRoot::create(temp.path().join("fresh")).unwrap();
    let mut project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &fresh,
    )
    .unwrap();
    review_passthrough(&project, &fresh);
    let bright = ExportSpec::new(ExportFormat::Cbz, temp.path().join("fresh.cbz"));
    assert!(
        export_project(&project, &fresh, &bright)
            .unwrap()
            .lossless_verified
    );
    assert_eq!(member(&bright.path, "page-00001.jpg"), original.as_slice());

    // A separate workspace records what was visible to the reviewer before the decoder fix.
    let legacy = WorkRoot::create(temp.path().join("legacy")).unwrap();
    project.revision = 0;
    let page = &mut project.pages[0];
    let source_path = legacy.resolve(&page.original_relpath).unwrap();
    let approved_path = legacy.resolve(&page.canonical_relpath).unwrap();
    fs::write(&source_path, original).unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([0, 105, 0]))
        .save(&approved_path)
        .unwrap();
    let approved = fs::read(&approved_path).unwrap();
    page.canonical_sha256 = Sha256Digest::from_bytes(&approved);
    let project = commit_project(&legacy, &project).unwrap();
    review_passthrough(&project, &legacy);
    assert!(verify_package(&project, &legacy, &bright.path).is_err());

    let mut spec = ExportSpec::new(ExportFormat::Cbz, temp.path().join("legacy.cbz"));
    assert!(
        export_project(&project, &legacy, &spec)
            .unwrap()
            .lossless_verified
    );
    assert_eq!(member(&spec.path, "page-00001.png"), approved);
    assert!(
        verify_package(&project, &legacy, &spec.path)
            .unwrap()
            .lossless_verified
    );
    spec.quality = ExportQuality::High;
    spec.path = temp.path().join("legacy-lossy.cbz");
    assert!(
        !export_project(&project, &legacy, &spec)
            .unwrap()
            .lossless_verified
    );
    let jpg = member(&spec.path, "0001.jpg");
    let pixels = colorizer_io::decode_character_image(&jpg)
        .unwrap()
        .into_rgb8();
    assert!(pixels.pixels().all(|p| p[1].abs_diff(105) <= 3));
    assert_eq!(fs::read(source_path).unwrap(), original.as_slice());
    assert_eq!(fs::read(approved_path).unwrap(), approved);
}

#[test]
fn verifies_every_quality_and_preserves_originals() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("color.png");
    let source = RgbaImage::from_fn(192, 128, |x, y| {
        let texture = (x * 73 + y * 113 + x * y * 13) % 23;
        Rgba([
            (x + texture) as u8,
            (y * 3 / 2 + texture) as u8,
            (100 + texture + x / 2) as u8,
            if x < 24 { 0 } else { 208 },
        ])
    });
    source.save(&input).unwrap();
    let root = WorkRoot::create(temp.path().join("book")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input.clone()),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let original = root.resolve(&project.pages[0].original_relpath).unwrap();
    let before = fs::read(&original).unwrap();
    let folder = temp.path().join("Book 色");
    fs::create_dir(&folder).unwrap();
    let pending = ExportSpec::new(ExportFormat::Cbz, folder.join("pending.cbz"));
    assert!(export_project(&project, &root, &pending).is_err());
    assert!(!pending.path.exists());
    review_passthrough(&project, &root);
    let mut stale = project.clone();
    stale.revision += 1;
    assert!(export_project(&stale, &root, &pending).is_err());
    assert!(!pending.path.exists());
    for (format, suffix) in [
        (ExportFormat::PngDir, ""),
        (ExportFormat::Cbz, ".cbz"),
        (ExportFormat::Pdf, ".pdf"),
    ] {
        let mut sizes = Vec::new();
        for (index, quality) in [
            ExportQuality::VeryLow,
            ExportQuality::Low,
            ExportQuality::Medium,
            ExportQuality::High,
            ExportQuality::Lossless,
        ]
        .into_iter()
        .enumerate()
        {
            let path = folder.join(format!("{format:?}-{index}{suffix}"));
            let spec = ExportSpec {
                quality,
                ..ExportSpec::new(format, &path)
            };
            let lossless = quality == ExportQuality::Lossless;
            assert_eq!(
                export_project(&project, &root, &spec)
                    .unwrap()
                    .lossless_verified,
                lossless
            );
            assert_eq!(
                verify_package(&project, &root, &path)
                    .unwrap()
                    .lossless_verified,
                lossless
            );
            if format == ExportFormat::PngDir {
                if lossless {
                    let page = path.join("page-00001.png");
                    assert_eq!(image::open(&page).unwrap().into_rgba8(), source);
                    assert_eq!(fs::read(page).unwrap(), before);
                } else {
                    let page = path.join("0001.jpg");
                    assert!(page.is_file());
                    image::RgbImage::from_pixel(192, 128, image::Rgb([0, 0, 0]))
                        .save(&page)
                        .unwrap();
                    assert!(verify_package(&project, &root, &path).is_err());
                }
            } else {
                sizes.push(fs::metadata(&path).unwrap().len());
            }
        }
        if format != ExportFormat::PngDir {
            assert!(
                sizes[0] < sizes[3] && sizes[0] < sizes[4],
                "{format:?}: {sizes:?}"
            );
        }
    }
    for (format, file) in [
        (ExportFormat::PngDir, "existing"),
        (ExportFormat::Cbz, "existing.cbz"),
    ] {
        let path = folder.join(file);
        let preserved = if format == ExportFormat::PngDir {
            fs::create_dir(&path).unwrap();
            path.join("existing.txt")
        } else {
            path.clone()
        };
        fs::write(&preserved, b"preserve").unwrap();
        assert!(export_project(&project, &root, &ExportSpec::new(format, path)).is_err());
        assert_eq!(fs::read(&preserved).unwrap(), b"preserve");
    }
    let missing = ExportSpec::new(ExportFormat::Pdf, folder.join("missing/book.pdf"));
    assert!(export_project(&project, &root, &missing).is_err());
    assert!(!folder.join("missing").exists());
    assert_eq!(fs::read(original).unwrap(), before);
    assert_eq!(fs::read(input).unwrap(), before);
    let spec = ExportSpec {
        quality: ExportQuality::Low,
        ..ExportSpec::new(ExportFormat::PngDir, temp.path().join("preview"))
    };
    assert!(export_preview(&project, &root, &spec).is_err());
    assert!(!spec.path.exists());
}

#[path = "support/tiff_orientation.rs"]
mod tiff_orientation;
