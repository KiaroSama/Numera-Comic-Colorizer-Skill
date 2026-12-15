#[allow(dead_code)]
#[path = "support/approved_appearance.rs"]
mod approved_appearance;
#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
#[path = "support/manual_admission.rs"]
mod manual_admission;
#[path = "support/mask_png_formats.rs"]
mod mask_png_formats;
mod support;

use approved_appearance::{approve_appearance, saved_files};
use colorizer_ir::{MaskSet, RenderJobRequest, Sha256Digest};
use colorizer_review::RegionEvidence;
use flow::{Flow, write};
use serde_json::{Value, json};
use std::{fs, process::Output};
use support::{read, run};

fn capabilities(f: &Flow, source_edit: &str) {
    write(
        f.temp.path().join("caps.json"),
        &json!({"schema_version":1,"tool_identity":"offline.manual-region-fixture",
            "observed_utc":"2026-12-14T00:00:00Z","schema_evidence":"Synthetic local fixture",
            "source_edit":source_edit,"max_references":0,"native_mask":"supported",
            "output_size_control":"supported","original_retrieval":"supported",
            "seed_control":"unsupported","async_jobs":"unsupported"}),
    );
}

fn prepare(f: &Flow) -> Vec<RenderJobRequest> {
    serde_json::from_value(f.ok([
        "jobs",
        "prepare",
        "--project",
        f.project_arg(),
        "--capabilities",
        "caps.json",
        "--mode",
        "smooth-field",
    ]))
    .unwrap()
}

fn begin(f: &Flow, job: &RenderJobRequest) -> Output {
    run(
        f.temp.path(),
        [
            "jobs",
            "begin-attempt",
            "--project",
            f.project_arg(),
            "--job",
            &job.render_job_id,
            "--capabilities",
            "caps.json",
        ],
    )
}

fn revise(f: &Flow, change: impl FnOnce(&mut Value)) {
    let page = &f.project().pages[0];
    let masks: MaskSet = read(f.work.join(format!("masks/{}.json", page.page_id)));
    let evidence: RegionEvidence =
        read(f.work.join(format!("masks/{}.regions.json", page.page_id)));
    let plane = |path: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(path.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let labels = image::open(f.work.join(masks.r_relpath.as_str()))
        .unwrap()
        .into_luma16()
        .into_raw();
    let mut override_data = json!({"width":masks.width,"height":masks.height,
        "p":plane(&masks.p_relpath),"e":plane(&masks.e_relpath),"u":plane(&masks.u_relpath),
        "a":plane(&masks.a_relpath),"r":labels,"regions":evidence.regions});
    change(&mut override_data);
    write(f.temp.path().join("manual-masks.json"), &override_data);
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page.page_id.as_str(),
        "--override",
        "manual-masks.json",
    ]);
}

fn unbound() -> Flow {
    split_regions(false)
}

fn split_regions(notch: bool) -> Flow {
    let f = Flow::new(1);
    f.lock_palette(0);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    revise(&f, |data| {
        let width = data["width"].as_u64().unwrap() as usize;
        for (i, label) in data["r"].as_array_mut().unwrap().iter_mut().enumerate() {
            if label.as_u64().unwrap() != 0 {
                let left = i % width < width / 2;
                let cutout = notch && i == 12 * width + 15;
                *label = json!(if left && !cutout { 1 } else { 2 });
            }
        }
        data["regions"] = json!([]);
    });
    revise(&f, |data| {
        for row in data["regions"].as_array_mut().unwrap() {
            row["resolved"] = json!(true);
            row["srgb"] = if row["label"] == 1 {
                json!([180, 220, 245])
            } else {
                json!([130, 195, 140])
            };
        }
    });
    capabilities(&f, "supported");
    f
}

fn assert_geometry(f: &Flow, job: &RenderJobRequest) {
    let evidence: RegionEvidence = read(f.work.join(format!("masks/{}.regions.json", job.page_id)));
    assert_eq!(job.region_mappings.len(), evidence.regions.len());
    for mapping in &job.region_mappings {
        let target = mapping
            .target
            .as_ref()
            .expect("manual region needs a spatial target");
        let row = evidence
            .regions
            .iter()
            .find(|row| row.label == target.label)
            .unwrap();
        assert_eq!(mapping.region_id.as_str(), target.label.to_string());
        assert_eq!(mapping.srgb, row.srgb.unwrap());
        assert_eq!(target.bounds, row.bounds);
        let labels_path = f.work.join(target.labels_relpath.as_str());
        assert_eq!(
            target.labels_sha256,
            Sha256Digest::from_file(&labels_path).unwrap()
        );
        let labels = image::open(labels_path).unwrap().into_luma16();
        assert_eq!(
            labels.dimensions(),
            (job.source_dims[0], job.source_dims[1])
        );
        assert_eq!(
            labels.get_pixel(target.interior[0], target.interior[1])[0],
            target.label
        );
        assert!(
            job.prompt_text
                .contains("Select pixels equal to target.label")
        );
    }
}

#[test]
fn resolved_direct_rgb_reaches_the_host_without_a_palette_anchor_or_invented_identity() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    assert_eq!(
        job.region_mappings.len(),
        2,
        "all reviewed direct RGB rows must reach the host"
    );
    assert!(job.references.is_empty());
    assert_geometry(&f, &job);
    for row in &job.region_mappings {
        assert!(row.character_id.is_none() && row.state_id.is_none());
        assert!(row.materials.is_empty() && row.selected_material_ref_id.is_none());
        assert_eq!(row.swatch_key, "manual-rgb");
    }
    let repeated = prepare(&f).remove(0);
    assert_eq!(repeated, job);
    let started = begin(&f, &job);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stdout)
    );
}

#[test]
fn named_manual_regions_require_the_exact_cast_appearance_without_an_anchor() {
    let f = Flow::new(1);
    approve_appearance(&f, "summer");
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported");
    let before = saved_files(&f.work.join("jobs"));
    let output = run(
        f.temp.path(),
        [
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ],
    );
    assert!(
        !output.status.success(),
        "a named manual binding must not bypass the cast gate"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("character-1:default"));
    assert_eq!(saved_files(&f.work.join("jobs")), before);
    approve_appearance(&f, "default");
    let job = prepare(&f).remove(0);
    assert_eq!(job.region_mappings.len(), 1);
    let row = &job.region_mappings[0];
    assert_eq!(row.character_id.as_deref(), Some("character-1"));
    assert_eq!(row.state_id.as_deref(), Some("default"));
    assert_eq!(row.swatch_key, "cloth.base");
    assert_geometry(&f, &job);
    assert!(begin(&f, &job).status.success());
}

#[test]
fn manual_palette_fallback_retains_colors_without_spatial_targets() {
    let f = unbound();
    capabilities(&f, "unsupported");
    let job = prepare(&f).remove(0);
    assert_eq!(job.expected_role, colorizer_ir::ArtifactRole::PaletteSheet);
    assert_eq!(job.region_mappings.len(), 2);
    assert!(job.region_mappings.iter().all(|row| row.target.is_none()));
    assert!(
        !job.prompt_text
            .contains("Select pixels equal to target.label")
    );
    let started = begin(&f, &job);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stdout)
    );
}

#[test]
fn direct_rgb_change_requires_a_new_request_without_spending_an_attempt() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    let request = f.work.join(format!("jobs/{}.json", job.render_job_id));
    let original = fs::read(&request).unwrap();
    // A valid reviewed color correction can leave the raster and mask revision unchanged.
    let evidence_path = f.work.join(format!("masks/{}.regions.json", job.page_id));
    let mut evidence: RegionEvidence = read(&evidence_path);
    evidence.regions[0].srgb = Some([220, 160, 80]);
    write(&evidence_path, &evidence);
    let output = begin(&f, &job);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("prepare a new job"));
    assert!(
        !f.work
            .join(format!("jobs/{}.attempts.json", job.render_job_id))
            .exists()
    );
    assert_eq!(fs::read(&request).unwrap(), original);
    let fresh = prepare(&f).remove(0);
    assert_ne!(fresh.render_job_id, job.render_job_id);
    assert_eq!(fresh.region_mappings[0].srgb, [220, 160, 80]);
    assert_eq!(fs::read(&request).unwrap(), original);
    assert!(begin(&f, &fresh).status.success());
}

#[test]
fn unresolved_regions_do_not_receive_invented_colors() {
    let f = unbound();
    revise(&f, |data| {
        data["regions"][1]["resolved"] = json!(false);
        data["regions"][1]["srgb"] = Value::Null;
    });
    let job = prepare(&f).remove(0);
    assert_eq!(job.region_mappings.len(), 1);
    assert_eq!(job.region_mappings[0].region_id.as_str(), "1");
    assert!(job.references.is_empty());
}

#[test]
fn explicitly_declared_non_cast_props_keep_their_manual_colors() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported");
    write(
        f.temp.path().join("props.json"),
        &json!({"schema_version":1,"appearances":[],
        "non_cast_props":[{"character_id":"character-1","state_id":"default"}]}),
    );
    f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "props.json",
    ]);
    let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
    write(
        f.temp.path().join("props-approval.json"),
        &json!({"schema_version":1,
        "packet_sha256":packet["packet_sha256"],"human_id":"synthetic-fixture-reviewer",
        "decision":"accept","evidence":"Explicit synthetic non-cast prop fixture"}),
    );
    f.ok([
        "cast",
        "human-approve",
        "--project",
        f.project_arg(),
        "--receipt",
        "props-approval.json",
    ]);
    let job = prepare(&f).remove(0);
    assert_eq!(job.region_mappings.len(), 1);
    assert_eq!(
        job.region_mappings[0].character_id.as_deref(),
        Some("character-1")
    );
    assert!(begin(&f, &job).status.success());
}

#[test]
fn manual_colors_and_material_anchors_share_a_page_without_duplicate_bindings() {
    let f = split_regions(true);
    // Release only the first reviewed color before assigning its material; keep the second.
    revise(&f, |data| {
        data["regions"][0]["resolved"] = json!(false);
        data["regions"][0]["srgb"] = Value::Null;
    });
    image::RgbImage::from_pixel(4, 4, image::Rgb([190, 80, 90]))
        .save(f.temp.path().join("coat.png"))
        .unwrap();
    write(
        f.temp.path().join("material.json"),
        &json!({"schema_version":1,"parts":[{
            "character_id":"hero","state_id":"default","part":"coat","replace_targets":true,
            "images":[{"path":"coat.png"}],"targets":[{"page_id":"p00001","label":1}]
        }]}),
    );
    f.ok([
        "references",
        "character-import",
        "--project",
        f.project_arg(),
        "--manifest",
        "material.json",
    ]);
    f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--character",
        "hero",
        "--state",
        "default",
    ]);
    let mut caps: Value = read(f.temp.path().join("caps.json"));
    caps["max_references"] = json!(1);
    write(f.temp.path().join("caps.json"), &caps);
    let job = prepare(&f).remove(0);
    assert_eq!(job.region_mappings.len(), 2);
    assert_eq!(job.references.len(), 1);
    assert_eq!(job.region_mappings[0].materials.len(), 1);
    assert_eq!(
        job.region_mappings[0].selected_material_ref_id.as_ref(),
        Some(&job.references[0].ref_id)
    );
    assert_eq!(job.region_mappings[1].swatch_key, "manual-rgb");
    assert!(job.region_mappings[1].materials.is_empty());
    assert_geometry(&f, &job);
    manual_admission::check_material_scope(&f, &job);
    assert!(begin(&f, &job).status.success());
}

#[test]
fn the_host_api_checks_manual_region_census_and_png_geometry_before_publication() {
    let f = unbound();
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let project = f.project();
    let palette = read(f.work.join("color-bible.json"));
    let style = read(f.work.join("style-lock.json"));
    let caps = read(f.temp.path().join("caps.json"));
    let prepare_api = || {
        colorizer_host::prepare_jobs(
            &project,
            &root,
            &caps,
            &palette,
            &style,
            colorizer_ir::ColorMode::SmoothField,
        )
    };
    let evidence = f
        .work
        .join(format!("masks/{}.regions.json", project.pages[0].page_id));
    let saved = fs::read(&evidence).unwrap();
    let before = saved_files(&f.work.join("jobs"));
    for case in [
        "bounds",
        "duplicate",
        "missing",
        "empty",
        "missing-rgb",
        "all-rgb-missing",
        "zero",
        "partial-identity",
        "palette-color",
    ] {
        let mut changed: Value = serde_json::from_slice(&saved).unwrap();
        match case {
            "bounds" => changed["regions"][0]["bounds"] = json!([0, 0, 1, 1]),
            "duplicate" => {
                let row = changed["regions"][0].clone();
                changed["regions"].as_array_mut().unwrap().push(row);
            }
            "missing" => {
                changed["regions"].as_array_mut().unwrap().pop();
            }
            "zero" => changed["regions"][0]["label"] = json!(0),
            "empty" => changed["regions"] = json!([]),
            "missing-rgb" => changed["regions"][0]["srgb"] = Value::Null,
            "all-rgb-missing" => {
                for row in changed["regions"].as_array_mut().unwrap() {
                    row["srgb"] = Value::Null;
                }
            }
            "partial-identity" => changed["regions"][0]["character_id"] = json!("hero"),
            "palette-color" => {
                changed["regions"][0]["character_id"] = json!("hero");
                changed["regions"][0]["state_id"] = json!("default");
                changed["regions"][0]["swatch_key"] = json!("coat");
            }
            _ => unreachable!(),
        }
        write(&evidence, &changed);
        assert!(prepare_api().is_err(), "{case}");
        assert_eq!(saved_files(&f.work.join("jobs")), before, "{case}");
        fs::write(&evidence, &saved).unwrap();
    }
    let masks: MaskSet = read(
        f.work
            .join(format!("masks/{}.json", project.pages[0].page_id)),
    );
    let raster = f.work.join(masks.r_relpath.as_str());
    let original = fs::read(&raster).unwrap();
    for (width, height, sixteen_bit) in [(32, 24, false), (31, 24, true), (32, 23, true)] {
        if sixteen_bit {
            image::ImageBuffer::from_pixel(width, height, image::Luma([1u16]))
                .save(&raster)
                .unwrap();
        } else {
            image::GrayImage::from_pixel(width, height, image::Luma([1u8]))
                .save(&raster)
                .unwrap();
        }
        assert!(
            prepare_api().is_err(),
            "{width}x{height}, sixteen_bit={sixteen_bit}"
        );
        assert_eq!(saved_files(&f.work.join("jobs")), before);
    }
    fs::write(raster, original).unwrap();
    assert_eq!(prepare_api().unwrap()[0].region_mappings.len(), 2);
}

#[test]
fn manual_host_targets_require_the_accepted_mask_pixels_even_when_bounds_are_unchanged() {
    let f = unbound();
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let project = f.project();
    let palette = read(f.work.join("color-bible.json"));
    let style = read(f.work.join("style-lock.json"));
    let caps = read(f.temp.path().join("caps.json"));
    let masks: MaskSet = read(
        f.work
            .join(format!("masks/{}.json", project.pages[0].page_id)),
    );
    let raster = f.work.join(masks.r_relpath.as_str());
    let original = fs::read(&raster).unwrap();
    let mut labels = image::load_from_memory(&original).unwrap().into_luma16();
    assert_eq!(labels[(8, 10)][0], 1);
    labels[(8, 10)][0] = 0;
    labels.save(&raster).unwrap();
    let before = saved_files(&f.work.join("jobs"));
    let prepared = colorizer_host::prepare_jobs(
        &project,
        &root,
        &caps,
        &palette,
        &style,
        colorizer_ir::ColorMode::SmoothField,
    );
    assert!(
        prepared.is_err(),
        "current bounds alone cannot establish accepted label membership"
    );
    assert_eq!(saved_files(&f.work.join("jobs")), before);
    fs::write(raster, original).unwrap();
    assert_eq!(prepare(&f)[0].region_mappings.len(), 2);
}

fn reject_mask_format(
    f: &Flow,
    relative: &colorizer_ir::RelativeWorkPath,
    changed: &[u8],
    reason: &str,
) {
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let project = f.project();
    let palette = read(f.work.join("color-bible.json"));
    let style = read(f.work.join("style-lock.json"));
    let caps = read(f.temp.path().join("caps.json"));
    let path = f.work.join(relative.as_str());
    let original = fs::read(&path).unwrap();
    assert_eq!(
        image::load_from_memory(changed).unwrap(),
        image::load_from_memory(&original).unwrap(),
        "the format test must preserve every decoded sample"
    );
    let snapshot = || {
        (
            fs::read(f.work.join("project.json")).unwrap(),
            saved_files(&f.work.join("jobs")),
        )
    };
    let before = snapshot();
    fs::write(&path, changed).unwrap();
    let result = colorizer_host::prepare_jobs(
        &project,
        &root,
        &caps,
        &palette,
        &style,
        colorizer_ir::ColorMode::SmoothField,
    );
    fs::write(path, original).unwrap();
    assert!(
        result.is_err(),
        "host preparation must reject this mask format"
    );
    assert!(result.unwrap_err().to_string().contains(reason));
    assert_eq!(snapshot(), before);
    assert_eq!(prepare(f)[0].region_mappings.len(), 2);
}

#[test]
fn host_api_rejects_subbyte_protection_even_when_decoded_samples_match() {
    let f = unbound();
    let project = f.project();
    let masks: MaskSet = read(
        f.work
            .join(format!("masks/{}.json", project.pages[0].page_id)),
    );
    let original = fs::read(f.work.join(masks.p_relpath.as_str())).unwrap();
    for depth in [1, 2, 4] {
        reject_mask_format(
            &f,
            &masks.p_relpath,
            &mask_png_formats::subbyte_gray(&original, depth),
            "native grayscale PNG",
        );
    }
}

#[test]
fn host_api_rejects_animated_masks_even_when_default_samples_match() {
    let f = unbound();
    let project = f.project();
    let masks: MaskSet = read(
        f.work
            .join(format!("masks/{}.json", project.pages[0].page_id)),
    );
    for relative in [&masks.p_relpath, &masks.r_relpath] {
        let original = fs::read(f.work.join(relative.as_str())).unwrap();
        let animated = mask_png_formats::animated(&original);
        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&animated)).unwrap();
        assert!(decoder.is_apng().unwrap());
        reject_mask_format(&f, relative, &animated, "still PNG");
    }
}

fn legacy_empty_request(f: &Flow) -> RenderJobRequest {
    let mut job = prepare(f).remove(0);
    // Reconstruct a synthetic pre-fix request. This is not a receipt from an external provider.
    job.region_mappings.clear();
    job.references.clear();
    store_historical_request(f, job)
}

fn store_historical_request(f: &Flow, mut job: RenderJobRequest) -> RenderJobRequest {
    job.render_job_id = "job".into();
    let prompt = colorizer_host::build_prompt_pack(
        &job,
        colorizer_host::RouteSelection::SourceEditNativeMask,
    )
    .unwrap();
    job.prompt_text = prompt.prompt.clone();
    job.forbidden_changes = prompt.forbidden_changes.clone();
    let palette: colorizer_ir::ColorBible = read(f.work.join("color-bible.json"));
    let style: colorizer_ir::StyleLock = read(f.work.join("style-lock.json"));
    job.render_job_id = format!(
        "job-{}",
        Sha256Digest::from_bytes(
            &serde_json::to_vec(&(
                &f.project().project_id,
                &job,
                &palette.content_sha256,
                &style.content_sha256,
            ))
            .unwrap()
        )
    );
    write(
        f.work.join(format!("jobs/{}.json", job.render_job_id)),
        &job,
    );
    write(
        f.work
            .join(format!("jobs/{}.prompt.json", job.render_job_id)),
        &prompt,
    );
    job
}

#[test]
fn legacy_empty_requests_require_fresh_preparation_but_existing_attempts_remain_reconcilable() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported");
    let legacy = legacy_empty_request(&f);
    let request = f.work.join(format!("jobs/{}.json", legacy.render_job_id));
    let original = fs::read(&request).unwrap();
    let history = f
        .work
        .join(format!("jobs/{}.attempts.json", legacy.render_job_id));
    let refused = begin(&f, &legacy);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stdout).contains("prepare a new job"));
    assert!(!history.exists());
    let fresh = prepare(&f).remove(0);
    assert_ne!(fresh.render_job_id, legacy.render_job_id);
    assert_eq!(fs::read(&request).unwrap(), original);

    // Model an attempt that the old release had already reserved before this fix.
    let caps = read(f.temp.path().join("caps.json"));
    let attempt =
        colorizer_ir::RenderAttempt::begin(&legacy, "attempt-0001".into(), 1, caps, &[]).unwrap();
    write(&history, &vec![attempt.clone()]);
    let pending = f.ok(["resume", "--project", f.project_arg()]);
    assert!(
        pending["recovery"]["reconcile_attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["render_job_id"] == legacy.render_job_id
                && row["attempt_id"] == attempt.attempt_id)
    );
    let page = &f.project().pages[0];
    let candidate_path = f.work.join("candidates/legacy-manual.png");
    image::RgbaImage::from_pixel(page.width, page.height, image::Rgba([252, 255, 255, 255]))
        .save(&candidate_path)
        .unwrap();
    write(
        f.temp.path().join("result.json"),
        &json!({
            "schema_version":1,"render_job_id":legacy.render_job_id,"attempt_id":attempt.attempt_id,
            "outcome":"succeeded","artifacts":[{"relpath":"candidates/legacy-manual.png",
                "role":"color_proposal","is_original":true,"sha256":Sha256Digest::from_file(candidate_path).unwrap()}]
        }),
    );
    assert_eq!(
        f.ok([
            "jobs",
            "ingest",
            "--project",
            f.project_arg(),
            "--result",
            "result.json"
        ])["kind"],
        "candidate_ready"
    );
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    assert!(
        colorizer_host::load_eligible_candidate(&root, &legacy.render_job_id)
            .unwrap()
            .is_some()
    );
    colorizer_host::verify_render_ingestion(&root, &f.project(), &legacy).unwrap();
    f.ok([
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ]);
    f.review();
    f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        "legacy.cbz",
    ]);
    let history_before = fs::read(&history).unwrap();
    let resume = || f.ok(["resume", "--project", f.project_arg()]);
    let approved = resume();
    let cover = f.project().pages[1].page_id.clone();
    assert_eq!(
        approved["recovery"]["accepted_pages"],
        json!([legacy.page_id, cover])
    );
    let archive = f.work.join(format!(
        "jobs/{}.{}.candidate.json",
        legacy.render_job_id, attempt.attempt_id
    ));
    let original_receipt = fs::read(&archive).unwrap();
    fs::write(&archive, b"{").unwrap();
    let blocked = resume();
    assert_eq!(blocked["recovery"]["accepted_pages"], json!([cover]));
    assert_eq!(
        blocked["recovery"]["unaccepted_pages"],
        json!([legacy.page_id])
    );
    assert!(blocked["recovery"]["blocked_review_reasons"][legacy.page_id.as_str()].is_string());
    assert_eq!(fs::read(&history).unwrap(), history_before);
    fs::write(&archive, &original_receipt).unwrap();
    assert_eq!(resume(), approved);
    let region_path = f
        .work
        .join(format!("masks/{}.regions.json", legacy.page_id));
    let saved_regions = fs::read(&region_path).unwrap();
    let mut regions: RegionEvidence = read(&region_path);
    regions.regions[0].srgb = Some([240, 255, 255]);
    write(&region_path, &regions);
    assert!(
        !run(
            f.temp.path(),
            [
                "export",
                "--project",
                f.project_arg(),
                "--out",
                "changed.cbz"
            ]
        )
        .status
        .success()
    );
    fs::write(&region_path, saved_regions).unwrap();
    f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        "restored.cbz",
    ]);
    assert_eq!(fs::read(&history).unwrap(), history_before);
    assert_eq!(fs::read(request).unwrap(), original);
}
