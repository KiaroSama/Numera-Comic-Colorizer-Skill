use colorizer_io::{
    ImportOptions, InputSpec, decode_character_image, import_project, read_character_image,
    verify_package,
};
use colorizer_ir::{ColorizerError, WorkRoot};
use std::{fs, io::Cursor};

const GREEN: &[u8] = include_bytes!("../../../tests/fixtures/rasters/split-green.jpg");

fn assert_green(image: image::DynamicImage) {
    let rgb = image.into_rgb8();
    assert_eq!(rgb.dimensions(), (16, 16));
    for pixel in rgb.pixels() {
        let [r, g, b] = pixel.0;
        assert!(r <= 2 && g >= 253 && b <= 3, "unexpected green {pixel:?}");
    }
}

#[test]
fn reg_reference_limits_rejects_oversized_sources_before_cropping() {
    // Change only the source JPEG's frame dimensions. No large raster is created.
    let mut large = GREEN.to_vec();
    let frame = large
        .windows(2)
        .position(|pair| pair == [0xff, 0xc0])
        .unwrap();
    large[frame + 5..frame + 7].copy_from_slice(&4096_u16.to_be_bytes());
    large[frame + 7..frame + 9].copy_from_slice(&4097_u16.to_be_bytes());
    assert!(matches!(
        decode_character_image(&large),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    assert_green(decode_character_image(GREEN).unwrap());
    let animated = include_bytes!("../../../tests/fixtures/rasters/animated.png");
    assert!(matches!(
        decode_character_image(animated),
        Err(ColorizerError::UnsupportedInput(_))
    ));
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("reference.jpg");
    let file = fs::File::create(&path).unwrap();
    file.set_len((32 << 20) + 1).unwrap();
    assert!(matches!(
        read_character_image(&path),
        Err(ColorizerError::BudgetExhausted(_))
    ));
}

#[test]
fn split_scan_jpeg_preserves_all_green_pixels_and_original_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("page.jpg");
    let root = WorkRoot::create(temp.path()).unwrap();
    fs::write(&input, GREEN).unwrap();

    let reference = decode_character_image(GREEN).unwrap();
    let comparison = image::load_from_memory(GREEN).unwrap().into_rgb8();
    println!(
        "Split-scan swatch at (8,8), original RGB [0, 255, 0], default decoder {:?}, selected decoder {:?}",
        comparison.get_pixel(8, 8).0,
        reference.to_rgb8().get_pixel(8, 8).0,
    );
    assert_green(reference);

    let input = InputSpec::SingleImage(input);
    let small = ImportOptions {
        max_pixels_per_page: 255,
        ..ImportOptions::default()
    };
    assert!(matches!(
        import_project(&input, &small, &root),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    assert!(!root.path().join("project.json").exists());
    let project = import_project(&input, &ImportOptions::default(), &root).unwrap();
    let page = &project.pages[0];
    assert_eq!(
        fs::read(root.resolve(&page.original_relpath).unwrap()).unwrap(),
        GREEN
    );
    assert_green(image::open(root.resolve(&page.canonical_relpath).unwrap()).unwrap());

    let expected = temp.path().join("reference.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([0, 255, 0]))
        .save(&expected)
        .unwrap();
    let reference_root = WorkRoot::create(temp.path().join("independent")).unwrap();
    let reference_project = import_project(
        &InputSpec::SingleImage(expected),
        &ImportOptions::default(),
        &reference_root,
    )
    .unwrap();
    let package = temp.path().join("delivery");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("0001.jpg"), GREEN).unwrap();
    let report = verify_package(&reference_project, &reference_root, &package).unwrap();
    assert!(!report.lossless_verified);
    let dark = image::RgbImage::from_pixel(16, 16, image::Rgb([0, 105, 0]));
    dark.save(package.join("0001.jpg")).unwrap();
    assert!(verify_package(&reference_project, &reference_root, &package).is_err());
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
