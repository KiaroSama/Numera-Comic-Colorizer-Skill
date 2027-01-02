use colorizer_ir::*;
use colorizer_vision::*;
use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};

#[test]
fn spot_color_does_not_classify_as_cover() {
    let mut image = RgbImage::from_pixel(80, 60, Rgb([225; 3]));
    assert_eq!(
        classify_page_image(&DynamicImage::ImageRgb8(image.clone())).0,
        PageClassification::Monochrome
    );
    for y in 10..16 {
        for x in 10..16 {
            image.put_pixel(x, y, Rgb([210, 50, 70]));
        }
    }
    let (kind, evidence) = classify_page_image(&DynamicImage::ImageRgb8(image));
    assert_eq!(kind, PageClassification::SpotColor);
    assert_eq!(evidence.colored_mask.get_pixel(12, 12).0[0], 255);
    let cover = DynamicImage::ImageRgb8(RgbImage::from_pixel(80, 60, Rgb([40, 130, 190])));
    assert_eq!(classify_page_image(&cover).0, PageClassification::Colored);

    // Binary manga panels have no intermediate gray pixels to count as
    // neutral art. Keep them editable without treating ordinary gutters,
    // sparse ink, codec noise or invisible samples as such panels.
    for (case, expected, neutral, visible, colored) in [
        ("binary", PageClassification::Mixed, 2048, 4096, 2048),
        ("gray", PageClassification::Mixed, 2048, 4096, 2048),
        ("binary_gray", PageClassification::Mixed, 2048, 4096, 2048),
        ("white", PageClassification::Colored, 0, 4096, 2048),
        ("black", PageClassification::Colored, 0, 4096, 2048),
        ("border", PageClassification::Colored, 0, 4096, 2048),
        ("text", PageClassification::Colored, 0, 4096, 2048),
        ("noise", PageClassification::Colored, 0, 4096, 2048),
        ("chromatic_tile", PageClassification::Colored, 0, 4096, 2056),
        ("transparent", PageClassification::Colored, 0, 2048, 2048),
        ("partial", PageClassification::Colored, 0, 4096, 2048),
        ("binary_only", PageClassification::Monochrome, 4096, 4096, 0),
        ("color_only", PageClassification::Colored, 0, 4096, 4096),
    ] {
        let pixels = RgbaImage::from_fn(64, 64, |x, y| {
            if case == "color_only" || (case != "binary_only" && x < 32) {
                return Rgba([210, 40, 60, 255]);
            }
            let binary = if (x / 4 + y / 4).is_multiple_of(2) {
                0
            } else {
                255
            };
            let gray = |v| Rgba([v, v, v, 255]);
            match case {
                "gray" => gray(127),
                "binary_gray" if x >= 48 => gray(127),
                "white" => gray(255),
                "black" => gray(0),
                "border" => gray(if x % 16 < 2 || y % 16 < 2 { 0 } else { 255 }),
                "text" => gray(if x % 8 == 2 && y % 8 < 5 { 0 } else { 255 }),
                "noise" => Rgba([binary, if binary == 0 { 1 } else { 254 }, binary, 255]),
                "chromatic_tile" if x.is_multiple_of(16) && y.is_multiple_of(16) => {
                    Rgba([210, 40, 60, 255])
                }
                "transparent" => Rgba([binary, binary, binary, 0]),
                "partial" => Rgba([binary, binary, binary, 128]),
                _ => gray(binary),
            }
        });
        let (kind, evidence) = classify_page_image(&DynamicImage::ImageRgba8(pixels.clone()));
        assert_eq!(kind, expected, "{case}");
        assert_eq!(evidence.monochrome_art_pixels, neutral, "{case}");
        assert_eq!(evidence.visible_pixels, visible, "{case}");
        assert_eq!(evidence.colored_pixels, colored, "{case}");
        assert_eq!(
            evidence.color_pixel_ratio,
            colored as f32 / visible as f32,
            "{case}"
        );
        for (pixel, mask) in pixels.pixels().zip(evidence.colored_mask.pixels()) {
            let [r, g, b, a] = pixel.0;
            let protected = a != 0 && r.max(g).max(b) != r.min(g).min(b);
            assert_eq!(mask.0[0], if protected { 255 } else { 0 }, "{case}");
        }
    }
}

#[test]
fn large_empty_balloon_is_uncertain_and_outer_panel_is_not() {
    let mut im = RgbImage::from_pixel(200, 160, Rgb([230; 3]));
    for (x, y, pixel) in im.enumerate_pixels_mut() {
        if x == 0
            || x == 199
            || y == 0
            || y == 159
            || ((30..=160).contains(&x)
                && (48..=108).contains(&y)
                && (x == 30 || x == 160 || y == 48 || y == 108))
        {
            *pixel = Rgb([0; 3]);
        }
    }
    let d = detect_protection(&DynamicImage::ImageRgb8(im), 2).unwrap();
    assert_eq!(d.uncertain[78 * 200 + 95], 255);
    assert_eq!(d.protected[78 * 200 + 95], 0);
    assert_eq!(d.uncertain[25 * 200 + 95], 0);
    assert!(
        d.shapes
            .iter()
            .any(|s| s.kind == ProtectionKind::Balloon && s.bounds == [28, 46, 135, 65])
    );
}

#[test]
fn protection_ignores_only_fully_transparent_hidden_pixels() {
    use image::{ImageBuffer, LumaA, Rgba};

    macro_rules! fixture {
        ($variant:ident, $paper:expr, $mark:expr) => {{
            let mut image = ImageBuffer::from_pixel(64, 64, $paper);
            for y in 30..32 {
                for x in 30..32 {
                    image.put_pixel(x, y, $mark);
                }
            }
            DynamicImage::$variant(image)
        }};
    }
    let rgba8 = |v, a| fixture!(ImageRgba8, Rgba([255; 4]), Rgba([v, v, v, a]));
    let rgba16 = |v, a| fixture!(ImageRgba16, Rgba([65535; 4]), Rgba([v, v, v, a]));
    let la8 = |v, a| fixture!(ImageLumaA8, LumaA([255; 2]), LumaA([v, a]));
    let la16 = |v, a| fixture!(ImageLumaA16, LumaA([65535; 2]), LumaA([v, a]));
    let rgba32f = |v, a| fixture!(ImageRgba32F, Rgba([1.0; 4]), Rgba([v, v, v, a]));
    for (hidden_black, hidden_white, partial_black, opaque_black, opaque_white) in [
        (
            rgba8(0, 0),
            rgba8(255, 0),
            rgba8(0, 1),
            rgba8(0, 255),
            rgba8(255, 255),
        ),
        (
            rgba16(0, 0),
            rgba16(65535, 0),
            rgba16(0, 1),
            rgba16(0, 65535),
            rgba16(65535, 65535),
        ),
        (
            la8(0, 0),
            la8(255, 0),
            la8(0, 1),
            la8(0, 255),
            la8(255, 255),
        ),
        (
            la16(0, 0),
            la16(65535, 0),
            la16(0, 1),
            la16(0, 65535),
            la16(65535, 65535),
        ),
        (
            rgba32f(0.0, 0.0),
            rgba32f(1.0, 0.0),
            rgba32f(0.0, 0.001),
            rgba32f(0.0, 1.0),
            rgba32f(1.0, 1.0),
        ),
    ] {
        let source = hidden_black.as_bytes().to_vec();
        let hidden_black_detection = detect_protection(&hidden_black, 2).unwrap();
        let hidden_white_detection = detect_protection(&hidden_white, 2).unwrap();
        let opaque_white_detection = detect_protection(&opaque_white, 2).unwrap();
        let partial_detection = detect_protection(&partial_black, 2).unwrap();
        let opaque_detection = detect_protection(&opaque_black, 2).unwrap();
        assert_eq!(hidden_black.as_bytes(), source.as_slice());
        for d in [&hidden_black_detection, &hidden_white_detection] {
            assert_eq!(d.shapes, opaque_white_detection.shapes);
            assert_eq!(d.protected, opaque_white_detection.protected);
            assert_eq!(d.uncertain, opaque_white_detection.uncertain);
            assert_eq!(d.protected[29 * 64 + 29], 0);
        }
        assert!(
            opaque_detection
                .shapes
                .iter()
                .any(|s| s.kind == ProtectionKind::TextOrMark)
        );
        assert_eq!(opaque_detection.protected[29 * 64 + 29], 255);
        assert_eq!(partial_detection.shapes, opaque_detection.shapes);
        assert_eq!(partial_detection.protected, opaque_detection.protected);
        assert_eq!(partial_detection.uncertain, opaque_detection.uncertain);
    }
}

#[test]
fn crop_samples_only_requested_pixels() {
    let mut image = RgbImage::from_pixel(12, 12, Rgb([0, 0, 255]));
    for y in 4..8 {
        for x in 4..8 {
            image.put_pixel(x, y, Rgb([255, 0, 0]));
        }
    }
    let img = DynamicImage::ImageRgb8(image);
    assert_eq!(
        sample_robust_swatch(&img, [4, 4, 4, 4]).unwrap().srgb,
        [255, 0, 0]
    );
    assert!(sample_robust_swatch(&img, [9, 9, 4, 4]).is_err());
}

fn page(img: &DynamicImage) -> Page {
    let hash = Sha256Digest::from_bytes(&img.to_rgba8().into_raw());
    Page {
        page_id: PageId::new("p1").unwrap(),
        source_order: 0,
        display_name: "Page 1".into(),
        original_relpath: RelativeWorkPath::new("originals/p1.png").unwrap(),
        original_sha256: hash.clone(),
        canonical_relpath: RelativeWorkPath::new("source/p1.png").unwrap(),
        canonical_sha256: hash,
        width: img.width(),
        height: img.height(),
        bit_depth: 8,
        has_alpha: false,
        exif_orientation: None,
        icc_policy: "srgb".into(),
        pdf_transform: None,
        is_spread: false,
        classification: PageClassification::Monochrome,
        color_pixel_ratio: 0.,
        mask_rev: None,
        layer_rev: None,
        rendered_rev: None,
        review_rev: None,
    }
}

#[test]
fn closed_light_dark_and_tailed_balloons_protect_interior_without_swallowing_page() {
    for (background, edge, interior) in [(230, 25, 255), (18, 235, 20), (200, 25, 125)] {
        let mut im = RgbImage::from_pixel(120, 90, Rgb([background; 3]));
        for y in 17..39 {
            for x in 20..54 {
                let line = x == 20 || x == 53 || y == 17 || y == 38;
                im.put_pixel(x, y, Rgb([if line { edge } else { interior }; 3]));
            }
        }
        // A tapered tail joins the outline.
        for (x, y) in [(35, 39), (35, 40), (36, 40), (36, 41)] {
            im.put_pixel(x, y, Rgb([edge; 3]));
        }
        let d = detect_protection(&DynamicImage::ImageRgb8(im), 2).unwrap();
        assert_eq!(
            d.protected[27 * 120 + 36],
            255,
            "background={background}; shapes={:?}",
            d.shapes
        );
        assert_eq!(d.protected[42 * 120 + 36], 255);
        assert_eq!(d.protected[60 * 120 + 90], 0);
    }
}

#[test]
fn open_balloon_exclusion_is_local_and_stacked_marks_include_halo() {
    let mut im = RgbImage::from_pixel(120, 90, Rgb([222; 3]));
    for y in 20..37 {
        for x in 22..52 {
            if x == 22 || (x == 51 && y >= 32) || y == 20 || y == 36 {
                im.put_pixel(x, y, Rgb([28; 3]));
            }
        }
    }
    for y in [48, 54, 60] {
        for x in 69..74 {
            im.put_pixel(x, y, Rgb([28; 3]));
        }
    }
    for x in 0..120 {
        im.put_pixel(x, 75, Rgb([18; 3]));
    }
    let d = detect_protection(&DynamicImage::ImageRgb8(im), 1).unwrap();
    assert!(
        d.shapes
            .iter()
            .any(|s| s.kind == ProtectionKind::OpenBalloon)
    );
    assert!(d.shapes.iter().any(|s| s.kind == ProtectionKind::Border));
    for (x, y) in [(34, 29), (68, 54), (100, 75)] {
        assert_ne!(d.protected[y * 120 + x], 0);
    }
    assert_eq!(d.protected[30 * 120 + 95], 0);
}

#[test]
fn masks_bind_regions_protect_existing_color_and_revise_atomically_in_memory() {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let mut img = RgbImage::from_pixel(100, 80, Rgb([240; 3]));
    img.put_pixel(16, 14, Rgb([190, 40, 50]));
    let img = DynamicImage::ImageRgb8(img);
    let mut page = page(&img);
    let (masks, mut buffers, regions) = build_masks(
        &page,
        &img,
        &ProtectionPolicy {
            halo: 2,
            min_editable_ratio: 1.0,
        },
        &root,
    )
    .unwrap();
    validate_masks(&page, &masks, &buffers, &regions, &root).unwrap();
    assert!(
        regions
            .findings
            .iter()
            .any(|f| f.code == DefectCode::RegionUnresolved)
    );
    assert!(buffers.protected(14 * 100 + 16));
    assert_eq!(buffers.a[14 * 100 + 16], 0);
    let editable = 20 * 100 + 24;
    assert_ne!(buffers.e[editable], 0);
    let mut invalid = buffers.clone();
    invalid.e[14 * 100 + 16] = 255;
    assert!(validate_masks(&page, &masks, &invalid, &regions, &root).is_err());
    let mut invalid = buffers.clone();
    invalid.a[14 * 100 + 16] = 255;
    assert!(validate_masks(&page, &masks, &invalid, &regions, &root).is_err());
    let mut bad_regions = regions.clone();
    bad_regions.regions[0].bounds[0] = 1000;
    assert!(validate_masks(&page, &masks, &buffers, &bad_regions, &root).is_err());
    page.mask_rev = Some(masks.revision);
    page.layer_rev = Some(1);
    page.rendered_rev = Some(1);
    page.review_rev = Some(1);
    buffers.e[editable] = 0;
    buffers.a[editable] = 0;
    buffers.p[editable] = 255;
    buffers.r[editable] = 0;
    let (next, buffers, regions) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    assert_eq!(next.revision, masks.revision + 1);
    assert_ne!(next.mask_sha256, masks.mask_sha256);
    assert_eq!(
        (page.layer_rev, page.rendered_rev, page.review_rev),
        (None, None, None)
    );
    validate_masks(&page, &next, &buffers, &regions, &root).unwrap();
    let path = root.path().join("review/overlay.png");
    render_mask_overlay_png(&img, &buffers, &path).unwrap();
    assert_eq!(image::open(path).unwrap().width(), 100);
}

#[test]
fn context_crop_keeps_cross_boundary_focal_region() {
    let crops = plan_context_crops(
        [80, 40],
        &[[0, 0, 40, 40], [40, 0, 40, 40]],
        &[[33, 14, 15, 10]],
        4,
    )
    .unwrap();
    assert!(crops[0].context[0] + crops[0].context[2] >= 52);
    assert!(crops[1].context[0] <= 29);
}

#[test]
fn mixed_art_preserves_colored_balloon_and_leaves_neutral_art_editable() {
    let mut im = RgbImage::from_pixel(120, 90, Rgb([172; 3]));
    for y in 8..82 {
        for x in 8..50 {
            im.put_pixel(x, y, Rgb([170, 77, 55]));
        }
    }
    for y in 24..45 {
        for x in 66..96 {
            let color = if x == 66 || x == 95 || y == 24 || y == 44 {
                [12; 3]
            } else {
                [188, 158, 93]
            };
            im.put_pixel(x, y, Rgb(color));
        }
    }
    // Thin hatching elsewhere must not cause the white interior to flood.
    for x in (64..111).step_by(4) {
        for y in 55..63 {
            im.put_pixel(x, y, Rgb([50; 3]));
        }
    }
    let img = DynamicImage::ImageRgb8(im);
    assert_eq!(classify_page_image(&img).0, PageClassification::Mixed);
    let detected = detect_protection(&img, 2).unwrap();
    assert_ne!(detected.protected[35 * 120 + 78], 0);
    assert_eq!(detected.protected[73 * 120 + 90], 0);
}

#[path = "support/protection_edits.rs"]
mod protection_edits;
