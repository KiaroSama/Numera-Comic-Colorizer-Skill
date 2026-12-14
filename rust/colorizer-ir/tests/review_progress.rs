use colorizer_ir::*;

fn colored_review() -> (Project, QaReport, ReviewEntry) {
    let source = Sha256Digest::from_bytes(b"unchanged canonical pixels");
    let mut project = Project::new(
        "colored-book",
        SourceSpec {
            kind: SourceKind::SingleImage,
            original_name: "cover.png".into(),
            page_count: 1,
            chapter_metadata: None,
        },
        "1.2.3",
    )
    .unwrap();
    let page_id = PageId::new("p00001").unwrap();
    project.pages.push(Page {
        page_id: page_id.clone(),
        source_order: 0,
        display_name: "cover.png".into(),
        original_relpath: RelativeWorkPath::new("originals/00001.bin").unwrap(),
        original_sha256: source.clone(),
        canonical_relpath: RelativeWorkPath::new("source/p00001.png").unwrap(),
        canonical_sha256: source.clone(),
        width: 16,
        height: 12,
        bit_depth: 16,
        has_alpha: true,
        exif_orientation: None,
        icc_policy: "srgb".into(),
        pdf_transform: None,
        is_spread: false,
        classification: PageClassification::Colored,
        color_pixel_ratio: 1.0,
        mask_rev: None,
        layer_rev: None,
        rendered_rev: None,
        review_rev: Some(0),
    });
    let report = QaReport {
        page_id: page_id.clone(),
        policy_version: "fixture-policy".into(),
        passed: true,
        hard_gate_failures: vec![],
        measured_findings: vec![],
        protected_changed_pixels: 0,
        editable_coverage_ratio: 0.0,
        source_sha256: source.clone(),
        rendered_sha256: source.clone(),
    };
    let entry = ReviewEntry {
        run_id: "fixture-review".into(),
        page_id,
        // The state-only helper retains its historical item identity.
        item_id: "page".into(),
        stage: 5,
        artifact_rev: 0,
        source_sha256: source.clone(),
        mask_sha256: source.clone(),
        region_map_sha256: source.clone(),
        context_sha256: source.clone(),
        layer_sha256: source.clone(),
        rendered_sha256: source.clone(),
        review_pack_sha256: source,
        reviewer_role: StageRole::Stage5aAdversarialReviewer,
        review_mode: ReviewMode::SequentialRolePass,
        worker_id: None,
        verdict: ReviewVerdict::Pass,
        defects: vec![],
        recorded_utc: "2026-12-14T00:00:00Z".into(),
    };
    (project, report, entry)
}

fn gate(project: &Project, report: &QaReport, entry: &ReviewEntry) -> PublicationGate {
    let ledger = ReviewLedger {
        schema_version: SCHEMA_VERSION,
        run_id: entry.run_id.clone(),
        entries: vec![entry.clone()],
    };
    PublicationGate::check(
        project,
        std::slice::from_ref(report),
        &ledger,
        std::slice::from_ref(entry),
    )
}

#[test]
fn state_only_gate_accepts_a_reviewed_unchanged_colored_source() {
    let (project, report, entry) = colored_review();
    project.validate().unwrap();
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored, project);
    assert!(restored.pages[0].has_current_review());
    assert_eq!(restored.pages[0].rendered_rev, None);
    assert_eq!(restored.pages[0].layer_rev, None);
    let approval = gate(&restored, &report, &entry);
    assert!(approval.allowed, "{:?}", approval.blockers);
}

#[test]
fn passthrough_review_requires_unchanged_pixels_and_a_current_artifact() {
    let (project, report, entry) = colored_review();
    let mut changed_report = report.clone();
    let mut changed_entry = entry.clone();
    changed_report.rendered_sha256 = Sha256Digest::from_bytes(b"different pixels");
    changed_entry.rendered_sha256 = changed_report.rendered_sha256.clone();
    assert!(!gate(&project, &changed_report, &changed_entry).allowed);

    let mut pending = project.clone();
    for classification in [
        PageClassification::Monochrome,
        PageClassification::SpotColor,
        PageClassification::Mixed,
    ] {
        pending.pages[0].classification = classification;
        assert!(!pending.pages[0].has_current_review());
        assert!(!gate(&pending, &report, &entry).allowed);
    }
    pending = project.clone();
    pending.pages[0].layer_rev = Some(1);
    assert!(!gate(&pending, &report, &entry).allowed);
    changed_entry = entry.clone();
    changed_entry.artifact_rev = 1;
    assert!(!gate(&project, &report, &changed_entry).allowed);
    changed_report = report.clone();
    changed_report.protected_changed_pixels = 1;
    assert!(!gate(&project, &changed_report, &entry).allowed);
    let ledger = ReviewLedger {
        schema_version: SCHEMA_VERSION,
        run_id: entry.run_id.clone(),
        entries: vec![],
    };
    assert!(!PublicationGate::check(&project, &[report], &ledger, &[entry],).allowed);
}

#[test]
fn a_stored_zero_render_is_never_a_passthrough_approval() {
    let (mut project, report, entry) = colored_review();
    for (classification, layer) in [
        (PageClassification::Colored, None),
        (PageClassification::Colored, Some(1)),
        (PageClassification::Monochrome, Some(1)),
    ] {
        let page = &mut project.pages[0];
        page.classification = classification;
        page.layer_rev = layer;
        page.rendered_rev = Some(0);
        assert_eq!(page.review_artifact_revision(), None);
        assert!(!page.has_current_review());
        assert!(!gate(&project, &report, &entry).allowed);
        assert!(project.validate().is_err());
    }
    let page = &mut project.pages[0];
    page.classification = PageClassification::Colored;
    page.layer_rev = None;
    page.rendered_rev = None;
    project.validate().unwrap();
    assert!(gate(&project, &report, &entry).allowed);
}

#[test]
fn state_only_gate_keeps_real_render_revision_and_digest_bindings() {
    let (mut project, mut report, mut entry) = colored_review();
    let page = &mut project.pages[0];
    page.classification = PageClassification::Monochrome;
    page.layer_rev = Some(2);
    page.rendered_rev = Some(2);
    page.review_rev = Some(2);
    entry.artifact_rev = 2;
    report.rendered_sha256 = Sha256Digest::from_bytes(b"approved new color");
    entry.rendered_sha256 = report.rendered_sha256.clone();
    assert!(gate(&project, &report, &entry).allowed);
    entry.artifact_rev = 1;
    assert!(!gate(&project, &report, &entry).allowed);
}
