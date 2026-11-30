use colorizer_io::{
    ExportFormat, ExportQuality, ExportSpec, ImportOptions, InputSpec, export_preview,
    export_project, import_project, verify_package,
};
use colorizer_ir::WorkRoot;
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
            let path = temp.path().join(format!("{format:?}-{index}{suffix}"));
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
    assert_eq!(fs::read(original).unwrap(), before);
    assert_eq!(fs::read(input).unwrap(), before);
    let spec = ExportSpec {
        quality: ExportQuality::Low,
        ..ExportSpec::new(ExportFormat::PngDir, temp.path().join("preview"))
    };
    assert!(export_preview(&project, &root, &spec).is_err());
    assert!(!spec.path.exists());
}
