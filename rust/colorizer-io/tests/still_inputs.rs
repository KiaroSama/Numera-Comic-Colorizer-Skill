use colorizer_io::{
    ImportOptions, InputSpec, decode_character_image, import_project, verify_package,
};
use colorizer_ir::{ColorizerError, WorkRoot};
use std::{fs, io::Cursor};

const GREEN: &[u8] = include_bytes!("../../../tests/fixtures/rasters/split-green.jpg");

fn rejects_split_scans<T>(result: Result<T, ColorizerError>) {
    assert!(
        matches!(result, Err(ColorizerError::UnsupportedInput(s)) if s.contains("separate scans") && s.contains("PNG"))
    );
}

#[test]
fn split_scan_jpeg_cannot_silently_change_approved_green() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("page.jpg");
    let root = WorkRoot::create(temp.path()).unwrap();
    fs::write(&input, GREEN).unwrap();
    rejects_split_scans(decode_character_image(GREEN));
    rejects_split_scans(import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    ));
    assert!(!root.path().join("project.json").exists());

    let corrected = temp.path().join("page.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([0, 255, 1]))
        .save(&corrected)
        .unwrap();
    let project = import_project(
        &InputSpec::SingleImage(corrected),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let package = temp.path().join("delivery");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("0001.jpg"), GREEN).unwrap();
    rejects_split_scans(verify_package(&project, &root, &package));
}

#[test]
fn still_references_accept_each_supported_format_and_reject_multiple_frames() {
    for bytes in [
        include_bytes!("../../../tests/fixtures/rasters/animated.png").as_slice(),
        include_bytes!("../../../tests/fixtures/rasters/animated.webp").as_slice(),
        include_bytes!("../../../tests/fixtures/rasters/pages.tiff").as_slice(),
    ] {
        assert!(
            matches!(decode_character_image(bytes), Err(ColorizerError::UnsupportedInput(s)) if s.contains("animated or multi-image"))
        );
    }
    for format in [
        image::ImageFormat::Jpeg,
        image::ImageFormat::Tiff,
        image::ImageFormat::WebP,
        image::ImageFormat::Png,
    ] {
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            16,
            16,
            image::Rgb([0, 255, 1]),
        ))
        .write_to(&mut encoded, format)
        .unwrap();
        let reference = decode_character_image(encoded.get_ref())
            .unwrap()
            .into_rgb8();
        assert_eq!(reference.dimensions(), (16, 16));
        assert!(reference.get_pixel(8, 8)[1] >= 250);
    }
}
