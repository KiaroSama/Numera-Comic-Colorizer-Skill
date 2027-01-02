use colorizer_ir::*;

#[test]
fn evidence_precedence_is_explicit() {
    use ReferenceSourceType::*;
    let sources = [
        UserLocked,
        LocalColoredPage,
        OfficialMaterial,
        AnimeReference,
        VerifiedWeb,
        Provisional,
    ];
    assert_eq!(
        sources.map(ReferenceSourceType::priority),
        [0, 1, 2, 3, 4, 5]
    );
}

#[test]
fn search_budget_is_per_character_and_state() {
    let states = [
        ("a".to_owned(), "school".to_owned()),
        ("a".to_owned(), "battle".to_owned()),
    ];
    let rounds = [(states[0].clone(), 3), (states[1].clone(), 1)]
        .into_iter()
        .collect();
    let briefs = build_search_briefs(&states, &rounds);
    assert_eq!(briefs.len(), 1);
    assert_eq!(briefs[0].state_id, "battle");
    assert_eq!(briefs[0].round, 2);
}

#[test]
fn lighting_override_stays_on_its_page() {
    let night = PageId::new("night").unwrap();
    let day = PageId::new("day").unwrap();
    let scene = SceneContext {
        revision: 1,
        overrides: vec![SceneLightingOverride {
            scene_id: "city".into(),
            page_ids: vec![night.clone()],
            temperature_bias: -0.2,
            saturation_multiplier: 0.8,
            tint_srgb: None,
        }],
    };
    assert_eq!(
        scene.lighting_for(&night).unwrap().unwrap().scene_id,
        "city"
    );
    assert!(scene.lighting_for(&day).unwrap().is_none());
}

#[test]
fn reference_ingestion_deduplicates_verified_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let path = RelativeWorkPath::new("references/sample.png").unwrap();
    std::fs::write(root.resolve(&path).unwrap(), b"staged fixture").unwrap();
    let mut record = ReferenceRecord {
        part: None,
        ref_id: "opening-page".into(),
        local_relpath: path,
        sha256: Sha256Digest::from_bytes(b"staged fixture"),
        source_type: ReferenceSourceType::LocalColoredPage,
        priority: 1,
        source_page_url: None,
        image_url_sanitized: None,
        retrieved_utc: "2026-11-28T00:00:00Z".into(),
        attribution: None,
        crop_rect: None,
        series_edition: None,
        character_id: None,
        state_id: None,
        lighting_note: None,
        status: ReviewStatus::Approved,
    };
    let mut bank = ReferenceBankFile::default();
    let first = ReferenceSubmission {
        schema_version: SCHEMA_VERSION,
        records: vec![record.clone()],
    };
    assert_eq!(
        ingest_references(&root, &mut bank, &first).unwrap().len(),
        1
    );
    record.ref_id = "duplicate".into();
    let second = ReferenceSubmission {
        schema_version: SCHEMA_VERSION,
        records: vec![record],
    };
    assert!(
        ingest_references(&root, &mut bank, &second)
            .unwrap()
            .is_empty()
    );
    assert_eq!(bank.records.len(), 1);
}

fn reference_fixture(root: &WorkRoot) -> ReferenceRecord {
    let local_relpath = RelativeWorkPath::new("references/fixture.png").unwrap();
    std::fs::write(root.resolve(&local_relpath).unwrap(), b"fixture").unwrap();
    ReferenceRecord {
        part: None,
        ref_id: "fixture".into(),
        local_relpath,
        sha256: Sha256Digest::from_bytes(b"fixture"),
        source_type: ReferenceSourceType::UserLocked,
        priority: 0,
        source_page_url: None,
        image_url_sanitized: None,
        retrieved_utc: "2026-12-21T00:00:00Z".into(),
        attribution: None,
        crop_rect: None,
        series_edition: None,
        character_id: None,
        state_id: None,
        lighting_note: None,
        status: ReviewStatus::Approved,
    }
}

fn submit(
    root: &WorkRoot,
    bank: &mut ReferenceBankFile,
    records: Vec<ReferenceRecord>,
) -> ColorizerResult<Vec<ReferenceRecord>> {
    ingest_references(
        root,
        bank,
        &ReferenceSubmission {
            schema_version: SCHEMA_VERSION,
            records,
        },
    )
}

#[test]
fn reg_ref_precedence_rejects_conflicting_provenance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let strong = reference_fixture(&root);
    let mut weak = strong.clone();
    weak.ref_id = "weak".into();
    weak.source_type = ReferenceSourceType::Provisional;
    weak.priority = weak.source_type.priority();
    weak.status = ReviewStatus::Provisional;
    for (first, second) in [(&strong, &weak), (&weak, &strong)] {
        let mut bank = ReferenceBankFile::default();
        assert!(submit(&root, &mut bank, vec![first.clone(), second.clone()]).is_err());
        assert!(bank.records.is_empty());
        submit(&root, &mut bank, vec![first.clone()]).unwrap();
        assert!(submit(&root, &mut bank, vec![second.clone()]).is_err());
        assert_eq!(bank.records, vec![first.clone()]);
        assert!(
            submit(&root, &mut bank, vec![first.clone()])
                .unwrap()
                .is_empty()
        );
        let mut incompatible = first.clone();
        incompatible.attribution = Some("changed".into());
        assert!(submit(&root, &mut bank, vec![incompatible]).is_err());
    }
    let mut bank = ReferenceBankFile::default();
    let mut left = strong.clone();
    left.ref_id = "left".into();
    left.character_id = Some("left".into());
    let mut right = left.clone();
    right.ref_id = "right".into();
    right.character_id = Some("right".into());
    assert_eq!(
        submit(&root, &mut bank, vec![left, right]).unwrap().len(),
        2
    );
}

#[test]
fn reg_schema_values_require_utc_and_valid_swatch_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let mut record = reference_fixture(&root);
    let mut bank = ReferenceBankFile::default();
    for bad in ["2026-02-30T00:00:00Z", "2026-12-21T00:00:00+00:00"] {
        record.retrieved_utc = bad.into();
        assert!(submit(&root, &mut bank, vec![record.clone()]).is_err());
        assert!(bank.records.is_empty());
    }
    record.retrieved_utc = "2026-12-21T00:00:00.123Z".into();
    submit(&root, &mut bank, vec![record.clone()]).unwrap();
    record.retrieved_utc = "2026-12-21T01:00:00Z".into();
    assert!(submit(&root, &mut bank, vec![record]).unwrap().is_empty());
    let project = Project::new(
        "fixture",
        SourceSpec {
            kind: SourceKind::Folder,
            original_name: "fixture".into(),
            page_count: 1,
            chapter_metadata: None,
        },
        "1",
    )
    .unwrap();
    let mut proposed = ColorBible {
        schema_version: SCHEMA_VERSION,
        revision: 0,
        locked: false,
        characters: vec![state("fixture", "base")],
        content_sha256: Sha256Digest::from_bytes(b"fixture"),
    };
    let mut swatch = proposed.characters[0].swatches.remove("coat.base").unwrap();
    swatch.evidence_ids = vec!["fixture".into()];
    for bad in ["", "bad/key"] {
        swatch.key = bad.into();
        proposed.characters[0]
            .swatches
            .insert(bad.into(), swatch.clone());
        assert!(lock_palette(&project, &proposed, &bank).is_err());
        assert!(validate_palette_evidence(&project, &proposed, &bank).is_err());
        proposed.characters[0].swatches.clear();
    }
    swatch.key = "coat.base".into();
    proposed.characters[0]
        .swatches
        .insert(swatch.key.clone(), swatch);
    assert!(lock_palette(&project, &proposed, &bank).is_ok());
    assert!(validate_palette_evidence(&project, &proposed, &bank).is_ok());
}

fn state(character: &str, outfit: &str) -> CharacterState {
    CharacterState {
        character_id: character.into(),
        state_id: outfit.into(),
        aliases: vec!["similar names".into()],
        distinguishing_features: vec!["collar".into()],
        anchors: vec![],
        swatches: [(
            "coat.base".into(),
            ColorSwatch {
                materials: vec![],
                key: "coat.base".into(),
                srgb: [0, 0, 0],
                linear_rgb: [0.; 3],
                oklab: [0.; 3],
                evidence_ids: vec!["opening".into()],
                version: 1,
                status: ReviewStatus::Approved,
            },
        )]
        .into_iter()
        .collect(),
    }
}

#[test]
fn palette_revision_invalidates_only_named_character_and_outfit() {
    let digest = Sha256Digest::from_bytes(b"fixture");
    let mut project = Project::new(
        "book",
        SourceSpec {
            kind: SourceKind::Folder,
            original_name: "book".into(),
            page_count: 3,
            chapter_metadata: None,
        },
        "1",
    )
    .unwrap();
    project.color_bible_rev = Some(1);
    project.status = ProjectStatus::Completed;
    for i in 0..3 {
        let id = format!("p{i}");
        project.pages.push(Page {
            page_id: PageId::new(&id).unwrap(),
            source_order: i,
            display_name: id.clone(),
            original_relpath: RelativeWorkPath::new(format!("originals/{id}.png")).unwrap(),
            original_sha256: digest.clone(),
            canonical_relpath: RelativeWorkPath::new(format!("source/{id}.png")).unwrap(),
            canonical_sha256: digest.clone(),
            width: 1,
            height: 1,
            bit_depth: 8,
            has_alpha: false,
            exif_orientation: None,
            icc_policy: "srgb".into(),
            pdf_transform: None,
            is_spread: false,
            classification: PageClassification::Monochrome,
            color_pixel_ratio: 0.,
            mask_rev: Some(1),
            layer_rev: Some(1),
            rendered_rev: Some(1),
            review_rev: Some(1),
        });
    }
    let current = ColorBible {
        schema_version: SCHEMA_VERSION,
        revision: 1,
        locked: true,
        characters: vec![
            state("a", "school"),
            state("a", "battle"),
            state("b", "school"),
        ],
        content_sha256: digest,
    };
    let mut revised = current.clone();
    revised.revision = 2;
    revised.characters[0]
        .swatches
        .get_mut("coat.base")
        .unwrap()
        .version = 2;
    let dependencies: Vec<_> = project
        .pages
        .iter()
        .zip(&current.characters)
        .map(|(p, c)| PaletteDependency {
            page_id: p.page_id.clone(),
            region_id: RegionId::new("coat").unwrap(),
            character_id: c.character_id.clone(),
            state_id: c.state_id.clone(),
        })
        .collect();
    let changed = revise_character_palette(
        &mut project,
        &current,
        &revised,
        "a",
        "school",
        &dependencies,
    )
    .unwrap();
    assert_eq!(changed.len(), 1);
    assert!(changed.contains_key(&project.pages[0].page_id));
    assert_eq!(
        project
            .pages
            .iter()
            .map(|p| p.review_rev)
            .collect::<Vec<_>>(),
        [None, Some(1), Some(1)]
    );
    assert_eq!(project.pages[0].mask_rev, Some(1));
    assert_eq!(project.status, ProjectStatus::ReviewRequired);
}

#[test]
fn external_reference_cannot_authorize_an_unidentified_character_or_appearance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let local = reference_fixture(&root);
    assert!(local.approves_binding("mira", "winter", "coat"));
    for source in [
        ReferenceSourceType::OfficialMaterial,
        ReferenceSourceType::AnimeReference,
        ReferenceSourceType::VerifiedWeb,
    ] {
        let mut record = local.clone();
        record.source_type = source;
        record.priority = source.priority();
        assert!(!record.approves_binding("mira", "winter", "coat"));
        record.character_id = Some("mira".into());
        record.state_id = Some("winter".into());
        record.part = Some("coat".into());
        assert!(!record.approves_binding("mira", "winter", "coat"));
        record.series_edition = Some(" ".into());
        record.source_page_url = Some("https://example.test/series/character".into());
        record.image_url_sanitized = Some("https://example.test/art/mira.png".into());
        assert!(!record.approves_binding("mira", "winter", "coat"));
        record.series_edition = Some("Fixture edition".into());
        assert!(record.approves_binding("mira", "winter", "coat"));
        assert!(!record.approves_binding("other", "winter", "coat"));
        assert!(!record.approves_binding("mira", "summer", "coat"));
        assert!(!record.approves_binding("mira", "winter", "hair"));
        record.source_page_url = Some("https://example.test/thumbnail/mira".into());
        assert!(!record.approves_binding("mira", "winter", "coat"));
    }
    let mut print = local;
    print.source_type = ReferenceSourceType::OfficialMaterial;
    print.priority = print.source_type.priority();
    print.character_id = Some("mira".into());
    print.state_id = Some("winter".into());
    print.series_edition = Some("Fixture print edition".into());
    print.attribution = Some("Publisher, vol. 1 color plate".into());
    assert!(print.approves_binding("mira", "winter", "coat"));
}

#[test]
fn verified_web_requires_original_provenance_and_provisional_cannot_be_approved() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let local_relpath = RelativeWorkPath::new("references/original.png").unwrap();
    let bytes = b"staged original fixture";
    std::fs::write(root.resolve(&local_relpath).unwrap(), bytes).unwrap();
    let original = ReferenceRecord {
        part: None,
        ref_id: "verified-original".into(),
        local_relpath,
        sha256: Sha256Digest::from_bytes(bytes),
        source_type: ReferenceSourceType::VerifiedWeb,
        priority: ReferenceSourceType::VerifiedWeb.priority(),
        source_page_url: Some("https://example.test/series/character".into()),
        image_url_sanitized: Some("https://example.test/images/character.png".into()),
        retrieved_utc: "2026-11-28T00:00:00Z".into(),
        attribution: None,
        crop_rect: None,
        series_edition: None,
        character_id: None,
        state_id: None,
        lighting_note: None,
        status: ReviewStatus::Approved,
    };
    let mut bank = ReferenceBankFile::default();
    let mut ingest = |record| {
        ingest_references(
            &root,
            &mut bank,
            &ReferenceSubmission {
                schema_version: SCHEMA_VERSION,
                records: vec![record],
            },
        )
    };
    let mut missing = original.clone();
    missing.source_page_url = None;
    assert!(matches!(
        ingest(missing),
        Err(ColorizerError::Validation(_))
    ));
    let mut missing = original.clone();
    missing.image_url_sanitized = None;
    assert!(matches!(
        ingest(missing),
        Err(ColorizerError::Validation(_))
    ));
    let mut thumbnail = original.clone();
    thumbnail.image_url_sanitized = Some("https://ENCRYPTED-TBN1.GSTATIC.COM/image".into());
    assert!(matches!(
        ingest(thumbnail),
        Err(ColorizerError::Validation(_))
    ));
    let mut thumbnail = original.clone();
    thumbnail.source_type = ReferenceSourceType::OfficialMaterial;
    thumbnail.priority = thumbnail.source_type.priority();
    thumbnail.source_page_url = Some("https://example.test/Thumbnails/card".into());
    assert!(matches!(
        ingest(thumbnail),
        Err(ColorizerError::Validation(_))
    ));
    let mut provisional = original.clone();
    provisional.source_type = ReferenceSourceType::Provisional;
    provisional.priority = provisional.source_type.priority();
    assert!(matches!(
        ingest(provisional),
        Err(ColorizerError::Validation(_))
    ));
    assert_eq!(ingest(original.clone()).unwrap(), vec![original]);
}
