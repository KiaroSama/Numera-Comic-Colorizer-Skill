use super::*;

#[test]
fn publication_and_review_retain_the_same_workspace_lock() {
    let f = Fixture::new();
    f.pack();
    let approved = ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]);
    let lock = f.root.lock().unwrap();
    colorizer_review::record_review_with_lock(&f.root, &approved, &lock).unwrap();
    let receipt = colorizer_review::review_receipt_with_lock(&f.project, &f.root, &lock).unwrap();
    assert_eq!(receipt.entries, approved.entries);
    assert!(
        colorizer_review::publication_gate_with_lock(&f.project, &f.root, &lock)
            .unwrap()
            .allowed
    );
    assert!(matches!(
        f.root.lock(),
        Err(colorizer_ir::ColorizerError::LockHeld(_))
    ));
    let other = Fixture::new();
    assert!(colorizer_review::record_review_with_lock(&other.root, &approved, &lock).is_err());
    assert!(!other.root.path().join("review/ledger.json").exists());
    assert!(
        colorizer_review::publication_gate_with_lock(&other.project, &other.root, &lock).is_err()
    );
    assert!(
        colorizer_review::review_receipt_with_lock(&other.project, &other.root, &lock).is_err()
    );
}

#[test]
fn checked_in_policy_is_exactly_the_builtin_policy() {
    let text = include_str!("../../../config/qa-policy.json");
    let policy = QaPolicy::from_json(text.as_bytes()).unwrap();
    assert_eq!(policy, QaPolicy::builtin().unwrap());
    assert_eq!(policy.defects.len(), 15);
    let changed = text.replace("\"value\": 0,", "\"value\": 1,");
    assert!(QaPolicy::from_json(changed.as_bytes()).is_err());
}

#[test]
fn source_mutation_and_protected_pixel_changes_are_hard_failures() {
    let f = Fixture::new();
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    output.put_pixel(0, 0, Rgba([1, 0, 0, 255]));
    output.save(f.rendered()).unwrap();
    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 1);
    assert!(codes(&report).contains(&DefectCode::ProtectedPixelChanged));
    assert!(!report.passed);
    fs::write(f.root.path().join("originals/one.png"), b"altered").unwrap();
    assert_eq!(codes(&f.qa()), [DefectCode::SourceMutated]);
}

#[test]
fn detects_a_same_luminance_chromatic_edge() {
    let f = Fixture::new();
    let (red, green) = ([255, 0, 0], [0, 148, 0]);
    let luma = |p: [u8; 3]| relative_luminance(p.map(srgb_u8_to_linear));
    assert!((luma(red) - luma(green)).abs() < 0.004);
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    for y in 0..8 {
        for x in 1..12 {
            let [r, g, b] = if x < 6 { red } else { green };
            output.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    output.save(f.rendered()).unwrap();
    f.refresh_author();
    assert!(codes(&f.qa()).contains(&DefectCode::NewChromaContour));
    protected_review::check_style_alpha();
}

#[test]
fn mandatory_artwork_cannot_be_painted_out_of_the_editable_mask() {
    let f = Fixture::new();
    f.write_inputs(true);
    f.refresh_author();
    let report = f.qa();
    assert_eq!(report.protected_changed_pixels, 0);
    assert!(codes(&report).contains(&DefectCode::RegionUnresolved));
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn comparison_pack_requires_full_page_even_without_flags() {
    let f = Fixture::new();
    assert!(f.qa().passed);
    let pack = f.pack();
    assert_eq!(pack.items.len(), 1);
    assert_eq!(pack.items[0].item_id, "full_page");
    assert_eq!(pack.review_pack_sha256, f.pack().review_pack_sha256);
    for (file, size) in [
        ("comparison.png", (24, 8)),
        ("mask-overlay.png", (12, 8)),
        ("difference.png", (12, 8)),
        ("swatches.png", (24, 24)),
        ("protected-boundary.png", (24, 8)),
        ("protected-boundary-2x.png", (48, 16)),
    ] {
        let path = f.root.path().join("review/p1").join(file);
        let img = image::open(&path).unwrap();
        assert_eq!((img.width(), img.height()), size);
        assert_eq!(pack.files[file], Sha256Digest::from_file(path).unwrap());
    }
    record_review(&f.root, &ledger(vec![])).unwrap();
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
    let pass = f
        .entry(ReviewMode::SequentialRolePass, Some("repairer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![pass])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    verify_review(&f.project, &f.root, &receipt).unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn recovery_bounds_review_images_and_clears_blockers_after_restoration() {
    let mut f = Fixture::new();
    f.pack();
    let approved = ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]);
    record_review(&f.root, &approved).unwrap();
    f.project.pages[0].review_rev = Some(1);
    let image = f.root.path().join("review/p1/comparison.png");
    let original = fs::read(&image).unwrap();
    let lock = f.root.lock().unwrap();
    let blockers = || colorizer_review::review_blockers_with_lock(&f.project, &f.root, &lock);
    let receipt = || colorizer_review::review_receipt_with_lock(&f.project, &f.root, &lock);
    assert!(blockers().unwrap().is_empty());

    fs::write(&image, [original.as_slice(), &[0]].concat()).unwrap();
    assert!(matches!(
        receipt(),
        Err(colorizer_ir::ColorizerError::BudgetExhausted(_))
    ));
    let blocked = blockers().unwrap();
    assert_eq!(blocked.len(), 1);
    assert!(blocked[&f.id].contains("comparison.png"));
    assert!(blocked[&f.id].contains("qa verify-review"));

    fs::write(&image, original).unwrap();
    for path in ["source/p1.png", "rendered/p1.png", "masks/p.png"] {
        let file = f.root.path().join(path);
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, b"damaged").unwrap();
        assert!(blockers().unwrap().contains_key(&f.id));
        fs::write(file, bytes).unwrap();
        assert!(blockers().unwrap().is_empty());
    }
    assert_eq!(receipt().unwrap().entries, approved.entries);
}

#[test]
fn rejects_duplicate_unknown_and_repair_role_review_entries() {
    let f = Fixture::new();
    f.pack();
    let pass = f.entry(ReviewMode::SequentialRolePass, None).unwrap();
    assert!(record_review(&f.root, &ledger(vec![pass.clone(), pass.clone()])).is_err());
    let mut wrong = pass.clone();
    wrong.reviewer_role = StageRole::Stage5bDefectRepair;
    assert!(record_review(&f.root, &ledger(vec![wrong])).is_err());
    let mut wrong = pass.clone();
    wrong.item_id = "other-crop".into();
    record_review(&f.root, &ledger(vec![wrong])).unwrap();
    assert!(review_receipt(&f.project, &f.root).is_err());
    let mut wrong = pass;
    wrong.page_id = PageId::new("wrong-page").unwrap();
    record_review(&f.root, &ledger(vec![wrong])).unwrap();
    assert!(review_receipt(&f.project, &f.root).is_err());
}

#[test]
fn independent_review_requires_a_different_worker_and_rejects_artifact_edits() {
    let f = Fixture::new();
    f.pack();
    for worker in [None, Some("repairer"), Some("author")] {
        assert!(f.entry(ReviewMode::IndependentAgent, worker).is_err());
    }
    let approved = f
        .entry(ReviewMode::IndependentAgent, Some("reviewer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![approved])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    let mut output = image::open(f.rendered()).unwrap().into_rgba8();
    output.put_pixel(5, 4, Rgba([250, 255, 255, 255]));
    output.save(f.rendered()).unwrap();
    assert!(verify_review(&f.project, &f.root, &receipt).is_err());
    assert!(!publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn a_repair_requires_a_fresh_stage_five_a_pass_even_when_pixels_match() {
    let mut f = Fixture::new();
    f.pack();
    let old = f.entry(ReviewMode::SequentialRolePass, None).unwrap();
    record_review(&f.root, &ledger(vec![old])).unwrap();
    let receipt = review_receipt(&f.project, &f.root).unwrap();
    f.project.pages[0].rendered_rev = Some(2);
    f.refresh_author();
    f.pack();
    assert!(verify_review(&f.project, &f.root, &receipt).is_err());
    let fresh = f
        .entry(ReviewMode::SequentialRolePass, Some("repairer"))
        .unwrap();
    record_review(&f.root, &ledger(vec![fresh])).unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);
}

#[test]
fn only_referenced_palette_changes_invalidate_an_accepted_page() {
    let mut f = Fixture::new();
    f.pack();
    record_review(
        &f.root,
        &ledger(vec![f.entry(ReviewMode::SequentialRolePass, None).unwrap()]),
    )
    .unwrap();
    assert!(publication_gate(&f.project, &f.root).unwrap().allowed);

    let bytes = fs::read(f.root.path().join("color-bible.json")).unwrap();
    let mut palette: ColorBible = serde_json::from_slice(&bytes).unwrap();
    let mut unrelated = palette.characters[0].clone();
    unrelated.character_id = "c2".into();
    palette.characters.push(unrelated);
    for index in [1, 0] {
        palette.revision += 1;
        palette.characters[index]
            .swatches
            .get_mut("hair.base")
            .unwrap()
            .version += 1;
        palette.content_sha256 = Sha256Digest::from_bytes(
            &serde_json::to_vec(&(palette.revision, &palette.characters)).unwrap(),
        );
        f.write("color-bible.json", &palette);
        f.project.color_bible_rev = Some(palette.revision);
        let qa = check_page(&f.project, &f.root, &f.id, &QaPolicy::builtin().unwrap()).unwrap();
        let gate = publication_gate(&f.project, &f.root).unwrap();
        assert_eq!(qa.clears_hard_gates(), index == 1, "{qa:?}");
        assert_eq!(gate.allowed, index == 1, "{gate:?}");
    }
}
