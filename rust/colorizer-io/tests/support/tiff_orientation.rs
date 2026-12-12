use super::{
    ExportFormat, ExportSpec, ImportOptions, InputSpec, export_project, import_project,
    review_passthrough, verify_package,
};
use colorizer_io::decode_character_image;
use colorizer_ir::WorkRoot;
use std::{fs, io::Cursor};
use tiff::{
    encoder::{TiffEncoder, colortype::RGB8},
    tags::Tag,
};

fn scan(orientation: Option<u16>) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut bytes).unwrap();
    let mut image = encoder.new_image::<RGB8>(3, 2).unwrap();
    if let Some(value) = orientation {
        image.encoder().write_tag(Tag::Orientation, value).unwrap();
    }
    let pixels: Vec<_> = (1..=6).flat_map(|red| [red, 100, 200]).collect();
    image.write_data(&pixels).unwrap();
    bytes.into_inner()
}

#[test]
fn tiff_page_and_reference_use_the_display_orientation_once() {
    let cases = [
        (None, [1, 2, 3, 4, 5, 6]),
        (Some(1), [1, 2, 3, 4, 5, 6]),
        (Some(2), [3, 2, 1, 6, 5, 4]),
        (Some(3), [6, 5, 4, 3, 2, 1]),
        (Some(4), [4, 5, 6, 1, 2, 3]),
        (Some(5), [1, 4, 2, 5, 3, 6]),
        (Some(6), [4, 1, 5, 2, 6, 3]),
        (Some(7), [6, 3, 5, 2, 4, 1]),
        (Some(8), [3, 6, 2, 5, 1, 4]),
    ];
    for (orientation, expected) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let original = scan(orientation);
        let input = tmp.path().join("scan.tif");
        fs::write(&input, &original).unwrap();
        let root = WorkRoot::create(tmp.path().join("work")).unwrap();
        let project = import_project(
            &InputSpec::SingleImage(input),
            &ImportOptions::default(),
            &root,
        )
        .unwrap();
        let page = &project.pages[0];
        let dimensions = if orientation.is_some_and(|o| o >= 5) {
            (2, 3)
        } else {
            (3, 2)
        };
        assert_eq!(page.exif_orientation, orientation.map(|value| value as u8));
        assert_eq!((page.width, page.height), dimensions);
        assert_eq!(page.is_spread, dimensions == (3, 2));
        assert_eq!(
            fs::read(root.resolve(&page.original_relpath).unwrap()).unwrap(),
            original
        );
        let canonical = image::open(root.resolve(&page.canonical_relpath).unwrap())
            .unwrap()
            .into_rgb8();
        let reference = decode_character_image(&original).unwrap().into_rgb8();
        assert_eq!(canonical, reference);
        assert_eq!(canonical.dimensions(), dimensions);
        assert_eq!(
            canonical.pixels().map(|p| p[0]).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn oriented_tiff_cover_remains_upright_across_lossless_deliveries() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("cover.tiff");
    fs::write(&input, scan(Some(6))).unwrap();
    let root = WorkRoot::create(tmp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    review_passthrough(&project, &root);
    for (format, name) in [
        (ExportFormat::PngDir, "pages"),
        (ExportFormat::Cbz, "book.cbz"),
        (ExportFormat::Pdf, "book.pdf"),
    ] {
        let path = tmp.path().join(name);
        let report = export_project(&project, &root, &ExportSpec::new(format, &path)).unwrap();
        assert_eq!(verify_package(&project, &root, &path).unwrap(), report);
        assert!(report.lossless_verified);
        let delivery = match format {
            ExportFormat::PngDir => InputSpec::Folder(path),
            ExportFormat::Cbz => InputSpec::Cbz(path),
            ExportFormat::Pdf => InputSpec::Pdf(path),
        };
        let destination = WorkRoot::create(tmp.path().join(format!("{name}-import"))).unwrap();
        let reopened = import_project(
            &delivery,
            &ImportOptions {
                pdf_dpi: 72.0,
                ..ImportOptions::default()
            },
            &destination,
        )
        .unwrap();
        let page = &reopened.pages[0];
        assert_eq!((page.width, page.height), (2, 3), "{format:?}");
        let pixels = image::open(destination.resolve(&page.canonical_relpath).unwrap())
            .unwrap()
            .into_rgb8();
        assert_eq!(
            pixels.pixels().map(|p| p[0]).collect::<Vec<_>>(),
            [4, 1, 5, 2, 6, 3],
            "{format:?}"
        );
    }
}
