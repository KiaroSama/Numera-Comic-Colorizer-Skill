use super::*;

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
