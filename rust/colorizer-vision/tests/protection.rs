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

fn correction_fixture() -> (tempfile::TempDir, WorkRoot, Page, MaskSet, MaskBuffers) {
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let mut image = RgbImage::from_pixel(100, 80, Rgb([240; 3]));
    for x in 15..85 {
        image.put_pixel(x, 16, Rgb([0; 3]));
    }
    let img = DynamicImage::ImageRgb8(image);
    let mut page = page(&img);
    let (masks, buffers, _) =
        build_masks(&page, &img, &ProtectionPolicy::default(), &root).unwrap();
    page.mask_rev = Some(masks.revision);
    (temp, root, page, masks, buffers)
}

const CORRECTION: MaskRevisionOptions<'static> = MaskRevisionOptions {
    allow_false_positive_removal: true,
    reason: Some("Correct an art outline"),
    reviewed_artwork: None,
};
const FIRST_OUTLINE_PIXEL: usize = 16 * 100 + 50;
const SECOND_OUTLINE_PIXEL: usize = FIRST_OUTLINE_PIXEL + 1;

#[test]
fn semantic_only_edit_preserves_automatic_protection_provenance() {
    let (_temp, root, mut page, masks, mut buffers) = correction_fixture();
    for id in &mut buffers.r {
        if *id != 0 {
            *id = 17;
        }
    }
    let (next, mut buffers, _) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    assert_eq!(
        load_auto_protection(&page, &next, &root).unwrap(),
        Some(buffers.p.clone())
    );
    page.layer_rev = Some(2);
    page.rendered_rev = Some(2);
    assert_ne!(buffers.p[FIRST_OUTLINE_PIXEL], 0);
    buffers.p[FIRST_OUTLINE_PIXEL] = 0;
    let (corrected, buffers, regions) =
        apply_mask_revision_with_options(&mut page, &next, buffers, &root, CORRECTION).unwrap();
    assert_eq!(corrected.revision, next.revision + 1);
    assert_ne!(corrected.mask_sha256, next.mask_sha256);
    assert_eq!(buffers.p[FIRST_OUTLINE_PIXEL], 0);
    assert_eq!(regions.regions[0].id, 17);
    assert_eq!(
        (page.layer_rev, page.rendered_rev, page.review_rev),
        (None, None, None)
    );
}

#[test]
fn false_positive_removal_requires_an_unreviewed_proposal_and_reason() {
    let (_temp, root, mut page, masks, buffers) = correction_fixture();
    assert!(!has_confirmed_or_manual_protection(&page, &masks, &root).unwrap());
    let corrected = |mut mask: MaskBuffers, i: usize| {
        assert_ne!(mask.p[i], 0);
        mask.p[i] = 0;
        mask.e[i] = 255;
        mask.a[i] = 255;
        mask.r[i] = 17;
        mask
    };
    let mut revised = corrected(buffers, FIRST_OUTLINE_PIXEL);
    for id in &mut revised.r {
        if *id != 0 {
            *id = 17;
        }
    }
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, revised.clone(), &root),
        Err(ColorizerError::Conflict(_))
    ));
    let options = CORRECTION;
    assert!(matches!(
        apply_mask_revision_with_options(
            &mut page,
            &masks,
            revised.clone(),
            &root,
            MaskRevisionOptions {
                reason: Some(" "),
                ..options
            }
        ),
        Err(ColorizerError::Conflict(_))
    ));
    page.review_rev = Some(2);
    assert!(matches!(
        apply_mask_revision_with_options(&mut page, &masks, revised.clone(), &root, options),
        Err(ColorizerError::Conflict(_))
    ));
    page.review_rev = None;
    page.rendered_rev = Some(2);
    page.layer_rev = Some(2);
    let (next, buffers, _) =
        apply_mask_revision_with_options(&mut page, &masks, revised, &root, options).unwrap();
    assert!(!has_confirmed_or_manual_protection(&page, &next, &root).unwrap());
    assert_eq!(next.revision, masks.revision + 1);
    assert_ne!(next.mask_sha256, masks.mask_sha256);
    assert_eq!(
        (page.layer_rev, page.rendered_rev, page.review_rev),
        (None, None, None)
    );
    let meta = root.path().join(format!(
        "masks/p1-{}-{}.meta.json",
        next.revision, next.mask_sha256
    ));
    let metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(meta).unwrap()).unwrap();
    assert_eq!(metadata["reason"], "Correct an art outline");
    page.layer_rev = Some(3);
    page.rendered_rev = Some(3);
    let (last, buffers, regions) = apply_mask_revision_with_options(
        &mut page,
        &next,
        corrected(buffers, SECOND_OUTLINE_PIXEL),
        &root,
        options,
    )
    .unwrap();
    assert_eq!(last.revision, next.revision + 1);
    assert_ne!(last.mask_sha256, next.mask_sha256);
    assert_eq!(
        (
            buffers.p[FIRST_OUTLINE_PIXEL],
            buffers.p[SECOND_OUTLINE_PIXEL]
        ),
        (0, 0)
    );
    assert_eq!(
        (
            buffers.r[FIRST_OUTLINE_PIXEL],
            buffers.r[SECOND_OUTLINE_PIXEL]
        ),
        (17, 17)
    );
    assert_eq!(regions.regions[0].id, 17);
    assert_eq!(
        (page.layer_rev, page.rendered_rev, page.review_rev),
        (None, None, None)
    );
}

#[test]
fn manually_added_protection_cannot_be_removed() {
    let (_temp, root, mut page, masks, mut buffers) = correction_fixture();
    let pixel = buffers
        .e
        .iter()
        .position(|&editable| editable != 0)
        .unwrap();
    buffers.p[pixel] = 255;
    buffers.e[pixel] = 0;
    buffers.a[pixel] = 0;
    buffers.r[pixel] = 0;
    let (next, mut buffers, _) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    assert!(!protection_reviewed(&page, &next, &root).unwrap());
    assert!(has_confirmed_or_manual_protection(&page, &next, &root).unwrap());
    assert_eq!(
        load_auto_protection(&page, &next, &root).unwrap().unwrap()[pixel],
        0
    );
    buffers.p[pixel] = 0;
    assert!(matches!(
        apply_mask_revision_with_options(&mut page, &next, buffers, &root, CORRECTION),
        Err(ColorizerError::Conflict(message)) if message == "confirmed or unverified protection cannot be removed"
    ));
    assert_eq!(page.mask_rev, Some(next.revision));
}

#[test]
fn ledger_confirmed_protection_stays_locked_after_semantic_edit() {
    let (_temp, root, mut page, masks, mut buffers) = correction_fixture();
    let pixel = buffers.e.iter().position(|&e| e != 0).unwrap();
    buffers.p[pixel] = 255;
    buffers.e[pixel] = 0;
    buffers.a[pixel] = 0;
    buffers.r[pixel] = 0;
    let (masks, mut buffers, _) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    let digest = &masks.mask_sha256;
    let ledger = ReviewLedger {
        schema_version: SCHEMA_VERSION,
        run_id: "run-1".into(),
        entries: vec![ReviewEntry {
            run_id: "run-1".into(),
            page_id: page.page_id.clone(),
            item_id: "p1".into(),
            stage: 5,
            artifact_rev: 1,
            source_sha256: page.canonical_sha256.clone(),
            mask_sha256: digest.clone(),
            region_map_sha256: digest.clone(),
            context_sha256: digest.clone(),
            layer_sha256: digest.clone(),
            rendered_sha256: digest.clone(),
            review_pack_sha256: digest.clone(),
            reviewer_role: StageRole::Stage5aAdversarialReviewer,
            review_mode: ReviewMode::SequentialRolePass,
            worker_id: None,
            verdict: ReviewVerdict::Pass,
            defects: vec![],
            recorded_utc: "2026-11-28T00:00:00Z".into(),
        }],
    };
    std::fs::write(
        root.path().join("review/ledger.json"),
        serde_json::to_vec(&ledger).unwrap(),
    )
    .unwrap();
    let mut removed = buffers.clone();
    removed.p[FIRST_OUTLINE_PIXEL] = 0;
    assert!(matches!(
        apply_mask_revision_with_options(&mut page, &masks, removed, &root, CORRECTION),
        Err(ColorizerError::Conflict(message)) if message == "confirmed or unverified protection cannot be removed"
    ));
    for id in &mut buffers.r {
        if *id != 0 {
            *id = 17;
        }
    }
    let (next, mut buffers, _) = apply_mask_revision(&mut page, &masks, buffers, &root).unwrap();
    assert!(!protection_reviewed(&page, &next, &root).unwrap());
    assert!(has_confirmed_or_manual_protection(&page, &next, &root).unwrap());
    assert_eq!(buffers.p[pixel], 255);
    buffers.p[FIRST_OUTLINE_PIXEL] = 0;
    assert!(matches!(
        apply_mask_revision_with_options(&mut page, &next, buffers, &root, CORRECTION),
        Err(ColorizerError::Conflict(message)) if message == "confirmed or unverified protection cannot be removed"
    ));
}

#[test]
fn automatic_protection_raster_must_match_the_bound_path_dimensions_and_digest() {
    let (_temp, root, mut page, masks, buffers) = correction_fixture();
    let path = root
        .resolve(masks.auto_p_relpath.as_ref().unwrap())
        .unwrap();
    let mut wrong_path = masks.clone();
    wrong_path.auto_p_relpath = Some(wrong_path.p_relpath.clone());
    assert!(matches!(
        apply_mask_revision(&mut page, &wrong_path, buffers.clone(), &root),
        Err(ColorizerError::Validation(_))
    ));
    let mut serialized = serde_json::to_value(&masks).unwrap();
    serialized["auto_p_relpath"] = serde_json::json!("masks/../p.png");
    assert!(serde_json::from_value::<MaskSet>(serialized).is_err());

    image::GrayImage::new(1, 1).save(&path).unwrap();
    assert!(matches!(
        has_confirmed_or_manual_protection(&page, &masks, &root),
        Err(ColorizerError::Validation(_))
    ));
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, buffers.clone(), &root),
        Err(ColorizerError::Validation(_))
    ));
    image::RgbImage::new(page.width, page.height)
        .save(&path)
        .unwrap();
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, buffers.clone(), &root),
        Err(ColorizerError::Validation(_))
    ));
    image::GrayImage::new(page.width, page.height)
        .save(&path)
        .unwrap();
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, buffers, &root),
        Err(ColorizerError::DigestMismatch(_))
    ));
    assert_eq!(page.mask_rev, Some(masks.revision));
}

#[test]
fn legacy_protection_needs_matching_automatic_metadata() {
    let (_temp, root, mut page, mut masks, mut buffers) = correction_fixture();
    let legacy_labels: Vec<_> = buffers.r.iter().flat_map(|v| v.to_le_bytes()).collect();
    let legacy_hash = Sha256Digest::from_bytes(
        &serde_json::to_vec(&(
            &page.page_id,
            &page.canonical_sha256,
            masks.revision,
            page.width,
            page.height,
            [&buffers.p, &buffers.e, &buffers.u, &buffers.a]
                .map(|bytes| Sha256Digest::from_bytes(bytes)),
            Sha256Digest::from_bytes(&legacy_labels),
        ))
        .unwrap(),
    );
    let original_hash = masks.mask_sha256.clone();
    for path in [
        &mut masks.p_relpath,
        &mut masks.e_relpath,
        &mut masks.u_relpath,
        &mut masks.a_relpath,
        &mut masks.r_relpath,
    ] {
        let legacy = RelativeWorkPath::new(
            path.as_str()
                .replace(original_hash.as_str(), legacy_hash.as_str()),
        )
        .unwrap();
        std::fs::copy(root.resolve(path).unwrap(), root.resolve(&legacy).unwrap()).unwrap();
        *path = legacy;
    }
    masks.auto_p_relpath = None;
    masks.mask_sha256 = legacy_hash.clone();
    let serialized = serde_json::to_value(masks).unwrap();
    assert!(serialized.get("auto_p_relpath").is_none());
    let masks: MaskSet = serde_json::from_value(serialized).unwrap();
    let meta_path = root.path().join(format!(
        "masks/p1-{}-{legacy_hash}.meta.json",
        masks.revision
    ));
    let record = |automatic, hash: &Sha256Digest| {
        let meta = serde_json::json!({"mask_sha256": hash, "automatic_proposal": automatic, "reason": null});
        std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    };
    buffers.p[FIRST_OUTLINE_PIXEL] = 0;
    assert!(has_confirmed_or_manual_protection(&page, &masks, &root).unwrap());
    for (automatic, hash) in [(false, &legacy_hash), (true, &original_hash)] {
        record(automatic, hash);
        assert!(has_confirmed_or_manual_protection(&page, &masks, &root).unwrap());
        assert!(matches!(
            apply_mask_revision_with_options(&mut page, &masks, buffers.clone(), &root, CORRECTION),
            Err(ColorizerError::Conflict(message)) if message == "confirmed or unverified protection cannot be removed"
        ));
    }
    record(true, &legacy_hash);
    assert!(!has_confirmed_or_manual_protection(&page, &masks, &root).unwrap());
    let (next, buffers, _) =
        apply_mask_revision_with_options(&mut page, &masks, buffers, &root, CORRECTION).unwrap();
    assert_eq!(
        load_auto_protection(&page, &next, &root).unwrap(),
        Some(buffers.p)
    );
}

#[test]
fn adjacent_semantic_regions_survive_revision_reload_and_composition() {
    use colorcore_rs::{
        BitDepth, CanonicalImage, ComposeOptions, CpuComputeKernel, RegionColor, RegionColorPlan,
        build_region_flat_field, compose_page,
    };
    let temp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(40, 20, Rgb([240; 3])));
    let mut page = page(&img);
    let (masks, mut override_mask, _) =
        build_masks(&page, &img, &ProtectionPolicy::default(), &root).unwrap();
    page.mask_rev = Some(masks.revision);
    for (i, label) in override_mask.r.iter_mut().enumerate() {
        *label = if i % 40 < 20 { 17 } else { 23 };
    }
    let mut unlabeled = override_mask.clone();
    unlabeled.r[0] = 0;
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, unlabeled, &root),
        Err(ColorizerError::Validation(_))
    ));
    let mut protected_label = override_mask.clone();
    protected_label.p[0] = 255;
    protected_label.e[0] = 0;
    protected_label.a[0] = 0;
    assert!(matches!(
        apply_mask_revision(&mut page, &masks, protected_label, &root),
        Err(ColorizerError::Validation(_))
    ));
    let (next, mut revised, regions) =
        apply_mask_revision(&mut page, &masks, override_mask, &root).unwrap();
    assert_eq!(
        regions.regions,
        [
            ArtRegion {
                id: 17,
                bounds: [0, 0, 20, 20],
                pixel_count: 400
            },
            ArtRegion {
                id: 23,
                bounds: [20, 0, 20, 20],
                pixel_count: 400
            },
        ]
    );
    revised.r = image::open(root.resolve(&next.r_relpath).unwrap())
        .unwrap()
        .into_luma16()
        .into_raw();
    validate_masks(&page, &next, &revised, &regions, &root).unwrap();
    assert_eq!((revised.r[19], revised.r[20]), (17, 23));
    let plan = RegionColorPlan {
        regions: [
            (17, RegionColor::from_srgb([230, 40, 40])),
            (23, RegionColor::from_srgb([40, 200, 70])),
        ]
        .into(),
    };
    let source = CanonicalImage::new(40, 20, BitDepth::Rgba8, img.to_rgba8().into_raw()).unwrap();
    let layer = build_region_flat_field(&revised, &plan).unwrap();
    let render = compose_page(
        &source,
        &revised,
        &layer,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )
    .unwrap()
    .image;
    assert!(render.pixel_bytes(19)[0] > render.pixel_bytes(19)[1]);
    assert!(render.pixel_bytes(20)[0] < render.pixel_bytes(20)[1]);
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

#[test]
fn mask_reload_rejects_implicit_grayscale_and_label_depth_conversions() {
    let (_temp, root, page, masks, _) = correction_fixture();
    let load = || colorizer_vision::masks::load_mask_buffers(&root, &masks);
    assert!(load().is_ok());
    let protection = root.resolve(&masks.p_relpath).unwrap();
    let original = std::fs::read(&protection).unwrap();
    image::load_from_memory(&original)
        .unwrap()
        .into_rgb8()
        .save(&protection)
        .unwrap();
    assert!(load().is_err());
    assert!(has_confirmed_or_manual_protection(&page, &masks, &root).is_err());
    std::fs::write(protection, original).unwrap();
    let labels = root.resolve(&masks.r_relpath).unwrap();
    let original = std::fs::read(&labels).unwrap();
    image::GrayImage::new(page.width, page.height)
        .save(&labels)
        .unwrap();
    assert!(load().is_err());
    std::fs::write(labels, original).unwrap();
    assert!(load().is_ok());
}
