use crate::{Result, eval_cases::check};
use colorizer_ir::*;
use image::{DynamicImage, Rgb, RgbImage};
use std::{collections::BTreeMap, fs};

mod batch;
mod palette_scope;
#[path = "eval_cases_domain/recovery.rs"]
mod recovery_fixture;

pub(super) fn run(case: u32) -> Option<Result<String>> {
    Some(match case {
        3..=6 | 8 => palette(case),
        10..=12 => protection(case),
        29 => batch::exercise(),
        37 => palette_scope::exercise(),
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
        attribution: matches!(
            kind,
            ReferenceSourceType::OfficialMaterial | ReferenceSourceType::AnimeReference
        )
        .then(|| "fixture official release".into()),
        crop_rect: None,
        series_edition: matches!(
            kind,
            ReferenceSourceType::OfficialMaterial | ReferenceSourceType::AnimeReference
        )
        .then(|| "fixture-edition-1".into()),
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
    let mut evidence = protection_shape(case, false)?;
    if case == 10 || case == 11 {
        evidence.push(' ');
        evidence.push_str(&protection_shape(case, true)?);
    }
    Ok(evidence)
}

fn protection_shape(case: u32, alternative: bool) -> Result<String> {
    use colorcore_rs::{
        BitDepth, CanonicalImage, ComposeOptions, CpuComputeKernel, MaskBuffers, RegionColor,
        RegionColorPlan, build_region_flat_field, compose_page,
    };
    let mut image = RgbImage::from_pixel(
        120,
        90,
        Rgb([if case == 10 && alternative { 48 } else { 222 }; 3]),
    );
    match case {
        10 => {
            let (outline, fill) = if alternative { (235, 20) } else { (25, 255) };
            for y in 17..39 {
                for x in 20..54 {
                    let edge = x == 20 || x == 53 || y == 17 || y == 38;
                    image.put_pixel(x, y, Rgb([if edge { outline } else { fill }; 3]));
                }
            }
            for (x, y) in [(35, 39), (35, 40), (36, 40), (36, 41)] {
                image.put_pixel(x, y, Rgb([outline; 3]));
            }
        }
        11 => {
            for y in [48, 54, 60] {
                for x in 69..74 {
                    if alternative {
                        image.put_pixel(y + 21, x - 21, Rgb([28; 3]));
                    } else {
                        image.put_pixel(x, y, Rgb([28; 3]));
                    }
                }
            }
        }
        _ => {
            for x in 0..120 {
                image.put_pixel(x, 75, Rgb([18; 3]));
            }
        }
    }
    let source = CanonicalImage::new(
        120,
        90,
        BitDepth::Rgba8,
        DynamicImage::ImageRgb8(image.clone()).to_rgba8().into_raw(),
    )?;
    let detected = colorizer_vision::detect_protection(&DynamicImage::ImageRgb8(image), 2)?;
    let (x, y) = match case {
        10 => (36, 27),
        11 if alternative => (75, 48),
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
    )?;
    let protected = detected.protected;
    let editable: Vec<_> = protected
        .iter()
        .zip(&detected.uncertain)
        .map(|(&p, &u)| if p == 0 && u == 0 { 255 } else { 0 })
        .collect();
    let masks = MaskBuffers {
        width: 120,
        height: 90,
        p: protected,
        e: editable.clone(),
        u: detected.uncertain,
        a: editable.clone(),
        r: editable.iter().map(|&v| u16::from(v != 0)).collect(),
    };
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([200, 140, 100]));
    let field = build_region_flat_field(&masks, &plan)?;
    let actual = compose_page(
        &source,
        &masks,
        &field,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )?
    .image;
    let annotated = match case {
        10 => [(36, 27), (36, 42)],
        11 if alternative => [(75, 48), (75, 49)],
        11 => [(69, 54), (70, 54)],
        _ => [(100, 75), (101, 75)],
    }
    .map(|(x, y)| y * 120 + x);
    let artwork = 33 * 120 + 103;
    let oracle = |masks: &MaskBuffers, actual: &CanonicalImage| {
        annotated.iter().all(|&i| masks.protected(i))
            && !masks.protected(artwork)
            && actual.pixel_bytes(artwork) != source.pixel_bytes(artwork)
            && (0..120 * 90)
                .all(|i| !masks.protected(i) || actual.pixel_bytes(i) == source.pixel_bytes(i))
    };
    let mut missing = masks.clone();
    missing.p[annotated[0]] = 0;
    missing.u[annotated[0]] = 0;
    missing.e[annotated[0]] = 255;
    missing.a[annotated[0]] = 255;
    missing.r[annotated[0]] = 1;
    let mut overbroad = masks.clone();
    overbroad.p.fill(255);
    let mut changed = actual.bytes().to_vec();
    changed[annotated[0] * 4] ^= 1;
    let changed = CanonicalImage::new(120, 90, BitDepth::Rgba8, changed)?;
    check(
        oracle(&masks, &actual)
            && !oracle(&missing, &actual)
            && !oracle(&overbroad, &actual)
            && !oracle(&masks, &changed),
        match case {
            10 if alternative => {
                "Annotated synthetic dark balloon samples and all detected protection retain exact RGBA after composition; adjacent art changes."
            }
            10 => {
                "Annotated synthetic light balloon samples and all detected protection retain exact RGBA after composition; adjacent art changes."
            }
            11 if alternative => {
                "Annotated synthetic horizontal marks and all detected protection retain exact RGBA after composition; adjacent art changes."
            }
            11 => {
                "Annotated synthetic vertical marks and all detected protection retain exact RGBA after composition; adjacent art changes."
            }
            _ => {
                "Annotated synthetic panel border and all detected protection retain exact RGBA after composition; adjacent art changes."
            }
        },
    )
}

#[cfg(test)]
#[test]
fn reg_accept_protection() {
    for case in 10..=12 {
        protection(case).unwrap();
    }
}

pub(super) fn recovery() -> Result<String> {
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
    recovery_fixture::imports()?;
    batch::exercise()?;
    colorizer_install::verify_update_recovery()?;
    Ok("Project journal, import before and after publication, merge refused and repeated publication, update before and after commit marker verified.".into())
}

#[cfg(test)]
#[test]
fn reg_accept_recovery() {
    recovery().unwrap();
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
