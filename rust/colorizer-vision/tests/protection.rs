use colorizer_ir::*;
use colorizer_vision::*;
use image::{DynamicImage, Rgb, RgbImage};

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
    let temp = std::env::temp_dir().join(format!("numera-vision-{}-masks", std::process::id()));
    let root = WorkRoot::create(&temp).unwrap();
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
    validate_masks(&page, &masks, &buffers, &regions).unwrap();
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
    assert!(validate_masks(&page, &masks, &invalid, &regions).is_err());
    let mut invalid = buffers.clone();
    invalid.a[14 * 100 + 16] = 255;
    assert!(validate_masks(&page, &masks, &invalid, &regions).is_err());
    let mut bad_regions = regions.clone();
    bad_regions.regions[0].bounds[0] = 1000;
    assert!(validate_masks(&page, &masks, &buffers, &bad_regions).is_err());
    page.mask_rev = Some(masks.revision);
    page.layer_rev = Some(1);
    page.rendered_rev = Some(1);
    page.review_rev = Some(1);
    buffers.e[editable] = 0;
    buffers.a[editable] = 0;
    buffers.p[editable] = 255;
    let (next, buffers, regions) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    assert_eq!(next.revision, masks.revision + 1);
    assert_ne!(next.mask_sha256, masks.mask_sha256);
    assert_eq!(
        (page.layer_rev, page.rendered_rev, page.review_rev),
        (None, None, None)
    );
    validate_masks(&page, &next, &buffers, &regions).unwrap();
    let path = root.path().join("review/overlay.png");
    render_mask_overlay_png(&img, &buffers, &path).unwrap();
    assert_eq!(image::open(path).unwrap().width(), 100);
    std::fs::remove_dir_all(temp).unwrap();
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

#[test]
fn correspondence_reports_alignment_and_outside_mask_changes() {
    use colorcore_rs::{BitDepth, CanonicalImage, CorrespondenceThresholds, RegionColorPlan};
    let a = CanonicalImage::new(
        2,
        1,
        BitDepth::Rgba8,
        vec![100, 100, 100, 255, 120, 120, 120, 255],
    )
    .unwrap();
    let b = CanonicalImage::new(
        2,
        1,
        BitDepth::Rgba8,
        vec![100, 0, 0, 255, 120, 120, 120, 255],
    )
    .unwrap();
    let small = CanonicalImage::new(1, 1, BitDepth::Rgba8, vec![100, 100, 100, 255]).unwrap();
    let masks = MaskBuffers {
        width: 2,
        height: 1,
        p: vec![255, 0],
        e: vec![0, 255],
        u: vec![0, 0],
        a: vec![0, 255],
        r: vec![0, 1],
    };
    let page_id = PageId::new("p1").unwrap();
    let thresholds = CorrespondenceThresholds::default();
    let plan = RegionColorPlan::default();
    let aligned = check_correspondence(&page_id, &a, &b, &masks, &plan, &thresholds).unwrap();
    assert!(
        aligned
            .findings
            .iter()
            .any(|f| f.code == DefectCode::ColorBleed)
    );
    let mismatched =
        check_correspondence(&page_id, &a, &small, &masks, &plan, &thresholds).unwrap();
    assert_eq!(mismatched.findings[0].code, DefectCode::CropAlignmentFailed);
}
