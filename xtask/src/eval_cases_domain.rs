use crate::{Result, eval_cases::check};
use colorizer_ir::*;
use image::{DynamicImage, Rgb, RgbImage};
use std::{collections::BTreeMap, fs};

pub(super) fn run(case: u32) -> Option<Result<String>> {
    Some(match case {
        3..=6 | 8 => palette(case),
        10..=12 => protection(case),
        28 => recovery(),
        29 => stale_assignment(),
        38 => coverage(),
        _ => return None,
    })
}

fn project() -> Result<Project> {
    Ok(Project::new(
        "fixture",
        SourceSpec {
            kind: SourceKind::Folder,
            original_name: "fixture".into(),
            page_count: 0,
            chapter_metadata: None,
        },
        "1",
    )?)
}

fn reference(
    id: &str,
    kind: ReferenceSourceType,
    state: &str,
    status: ReviewStatus,
) -> Result<ReferenceRecord> {
    Ok(ReferenceRecord {
        part: None,
        ref_id: id.into(),
        local_relpath: RelativeWorkPath::new(format!("references/{id}.png"))?,
        sha256: Sha256Digest::from_bytes(id.as_bytes()),
        source_type: kind,
        priority: kind.priority(),
        source_page_url: None,
        image_url_sanitized: None,
        retrieved_utc: "2026-01-01T00:00:00Z".into(),
        attribution: None,
        crop_rect: None,
        series_edition: None,
        character_id: Some("character".into()),
        state_id: Some(state.into()),
        lighting_note: None,
        status,
    })
}

fn state(outfit: &str, evidence: &str, rgb: [u8; 3]) -> CharacterState {
    CharacterState {
        character_id: "character".into(),
        state_id: outfit.into(),
        aliases: vec![],
        distinguishing_features: vec![],
        anchors: vec![],
        swatches: BTreeMap::from([(
            "coat".into(),
            ColorSwatch {
                materials: vec![],
                key: "coat".into(),
                srgb: rgb,
                linear_rgb: [0.2; 3],
                oklab: [0.2; 3],
                evidence_ids: vec![evidence.into()],
                version: 1,
                status: ReviewStatus::Approved,
            },
        )]),
    }
}

fn palette(case: u32) -> Result<String> {
    let project = project()?;
    let mut bank = ReferenceBankFile::default();
    bank.records.push(reference(
        "official",
        ReferenceSourceType::OfficialMaterial,
        "day",
        ReviewStatus::Approved,
    )?);
    bank.records.push(reference(
        "anime",
        ReferenceSourceType::AnimeReference,
        "night",
        ReviewStatus::Approved,
    )?);
    let mut proposed = ColorBible {
        schema_version: SCHEMA_VERSION,
        revision: 0,
        locked: false,
        characters: vec![state("day", "official", [10, 20, 30])],
        content_sha256: Sha256Digest::from_bytes(b""),
    };
    match case {
        3 => {
            let mut disputed = reference(
                "cover",
                ReferenceSourceType::LocalColoredPage,
                "day",
                ReviewStatus::Conflicted,
            )?;
            disputed.lighting_note = Some("stylized lighting".into());
            bank.records.push(disputed);
            let original = lock_palette(&project, &proposed, &bank)?;
            proposed.characters[0] = state("day", "cover", [90, 80, 70]);
            check(
                lock_palette(&project, &proposed, &bank).is_err()
                    && original.characters[0].swatches["coat"].srgb == [10, 20, 30],
                "Explicitly conflicted cover evidence cannot replace the approved swatch.",
            )
        }
        4 => {
            proposed.characters[0] = state("day", "anime", [90, 80, 70]);
            check(
                bank.records[0].priority < bank.records[1].priority
                    && lock_palette(&project, &proposed, &bank).is_err(),
                "Official evidence ranks above adaptation evidence; the wrong outfit cannot use the adaptation swatch.",
            )
        }
        5 => {
            proposed.characters[0].anchors.push(RegionAnchor {
                scope: None,
                target_region_id: RegionId::new("accessory")?,
                reference_id: "official".into(),
                reference_crop: [0, 0, 1, 1],
                swatch_key: "coat".into(),
                confidence: 0.2,
                verified: false,
            });
            check(
                lock_palette(&project, &proposed, &bank).is_err(),
                "Unverified small-accessory anchor cannot be locked.",
            )
        }
        6 => {
            proposed
                .characters
                .push(state("night", "anime", [90, 80, 70]));
            let locked = lock_palette(&project, &proposed, &bank)?;
            check(
                locked.characters[0].swatches["coat"].srgb == [10, 20, 30]
                    && locked.characters[1].swatches["coat"].srgb == [90, 80, 70],
                "Two outfit states retain distinct locked colors.",
            )
        }
        _ => {
            let temp = tempfile::tempdir()?;
            let root = WorkRoot::create(temp.path())?;
            let mut thumbnail = reference(
                "thumbnail",
                ReferenceSourceType::VerifiedWeb,
                "day",
                ReviewStatus::Approved,
            )?;
            thumbnail.image_url_sanitized = Some("https://example.com/thumbnail.png".into());
            let path = root.resolve(&thumbnail.local_relpath)?;
            fs::write(path, b"synthetic thumbnail")?;
            thumbnail.sha256 = Sha256Digest::from_bytes(b"synthetic thumbnail");
            let submission = ReferenceSubmission {
                schema_version: SCHEMA_VERSION,
                records: vec![thumbnail],
            };
            check(
                ingest_references(&root, &mut ReferenceBankFile::default(), &submission).is_err(),
                "Thumbnail-only web evidence without an opened source page is rejected.",
            )
        }
    }
}

fn protection(case: u32) -> Result<String> {
    let mut image = RgbImage::from_pixel(120, 90, Rgb([222; 3]));
    match case {
        10 => {
            for y in 17..39 {
                for x in 20..54 {
                    let edge = x == 20 || x == 53 || y == 17 || y == 38;
                    image.put_pixel(x, y, Rgb(if edge { [25; 3] } else { [255; 3] }));
                }
            }
            for (x, y) in [(35, 39), (35, 40), (36, 40), (36, 41)] {
                image.put_pixel(x, y, Rgb([25; 3]));
            }
        }
        11 => {
            for y in [48, 54, 60] {
                for x in 69..74 {
                    image.put_pixel(x, y, Rgb([28; 3]));
                }
            }
        }
        _ => {
            for x in 0..120 {
                image.put_pixel(x, 75, Rgb([18; 3]));
            }
        }
    }
    let detected = colorizer_vision::detect_protection(&DynamicImage::ImageRgb8(image), 2)?;
    let (x, y) = match case {
        10 => (36, 27),
        11 => (69, 54),
        _ => (100, 75),
    };
    check(
        detected.protected[y * 120 + x] != 0 && detected.protected[33 * 120 + 103] == 0,
        match case {
            10 => {
                "Closed synthetic balloon interior is protected without swallowing unrelated art."
            }
            11 => "Synthetic stacked marks are protected without coloring adjacent art.",
            _ => "A synthetic panel border is protected without excluding adjacent artwork.",
        },
    )
}

fn stale_assignment() -> Result<String> {
    let p = project()?;
    let row = AssignmentReceipt {
        project_id: p.project_id.clone(),
        project_revision: p.revision,
        worker_id: "worker".into(),
        generation: 2,
        role: StageRole::Stage5aAdversarialReviewer,
        canonical_writer: false,
        read_only: true,
        nested: false,
        approves_own_work: false,
        page_ids: vec![],
        dependencies: [("palette".into(), Sha256Digest::from_bytes(b"palette-v1"))]
            .into_iter()
            .collect(),
    };
    check(
        validate_assignments(&p, std::slice::from_ref(&row), 2, "coordinator").is_ok()
            && validate_assignments(&p, std::slice::from_ref(&row), 3, "coordinator").is_err(),
        "A current palette-bound assignment validates; an old generation fails.",
    )
}

fn recovery() -> Result<String> {
    for promoted in [false, true] {
        let tmp = tempfile::tempdir()?;
        let root = WorkRoot::create(tmp.path())?;
        let mut next = commit_project(&root, &project()?)?;
        let path = root.path().join("project.json");
        let previous_sha256 = Sha256Digest::from_file(&path)?;
        next.revision += 1;
        next.status = ProjectStatus::InProgress;
        let bytes = serde_json::to_vec(&next)?;
        let intent = serde_json::json!({"previous_sha256":previous_sha256,"next_sha256":Sha256Digest::from_bytes(&bytes),"next":next});
        let intent_path = root.path().join("project.intent.json");
        fs::write(&intent_path, serde_json::to_vec(&intent)?)?;
        if promoted {
            fs::write(&path, &bytes)?;
        }
        check(
            load_project(&root)? == next && !intent_path.exists(),
            "Interrupted project commit recovers before and after promotion.",
        )?;
    }
    Ok("Project journal recovery verified before and after promotion; other crash boundaries are not exercised by this fixture.".into())
}

fn coverage() -> Result<String> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("art.png");
    let image = image::RgbaImage::from_pixel(20, 20, image::Rgba([170, 170, 170, 128]));
    image.save(&path)?;
    let root = WorkRoot::create(tmp.path())?;
    let project = colorizer_io::import_project(
        &colorizer_io::InputSpec::SingleImage(path),
        &colorizer_io::ImportOptions::default(),
        &root,
    )?;
    let (_, _, regions) = colorizer_vision::build_masks(
        &project.pages[0],
        &DynamicImage::ImageRgba8(image),
        &colorizer_vision::ProtectionPolicy::default(),
        &root,
    )?;
    check(
        regions.findings.iter().any(|f| {
            f.code == DefectCode::RegionUnresolved && f.severity == FindingSeverity::HardFail
        }),
        "Insufficient editable coverage produces a hard region-unresolved finding.",
    )
}
