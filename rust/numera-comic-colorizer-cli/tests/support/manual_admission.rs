//! Exercise fresh admission without turning historical attempts into new submissions.
use super::*;
use colorizer_ir::{ColorBible, WorkRoot};

#[path = "host_selection.rs"]
mod host_selection;

pub(super) fn check_material_scope(f: &Flow, job: &RenderJobRequest) {
    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let project = f.project();
    let style = read(f.work.join("style-lock.json"));
    let caps = read(f.temp.path().join("caps.json"));
    let locked: ColorBible = read(f.work.join("color-bible.json"));
    let other = job.region_mappings[1].target.as_ref().unwrap();
    let before = saved_files(&f.work.join("jobs"));
    for change in ["membership", "interior", "bounds", "label"] {
        let mut bible = locked.clone();
        let scope = bible
            .characters
            .iter_mut()
            .flat_map(|entry| &mut entry.anchors)
            .find_map(|anchor| anchor.scope.as_mut())
            .unwrap();
        match change {
            "membership" => {
                scope.membership_sha256 = Some(Sha256Digest::from_bytes(b"wrong region"))
            }
            "interior" => {
                let [x, y, w, h] = scope.target.bounds;
                assert!((x..x + w).contains(&15) && (y..y + h).contains(&12));
                let labels = image::open(f.work.join(scope.target.labels_relpath.as_str()))
                    .unwrap()
                    .into_luma16();
                assert_eq!(labels[(15, 12)][0], other.label);
                scope.target.interior = [15, 12];
            }
            "bounds" => scope.target.bounds = [0, 0, job.source_dims[0], job.source_dims[1]],
            "label" => scope.target.label = other.label,
            _ => unreachable!(),
        }
        bible.content_sha256 = Sha256Digest::from_bytes(
            &serde_json::to_vec(&(bible.revision, &bible.characters)).unwrap(),
        );
        bible
            .validate_locked_revision(project.color_bible_rev)
            .unwrap();
        let result = colorizer_host::prepare_jobs(
            &project,
            &root,
            &caps,
            &bible,
            &style,
            colorizer_ir::ColorMode::SmoothField,
        );
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("stale character target geometry or membership"),
            "{change}: {error}"
        );
        assert_eq!(before, saved_files(&f.work.join("jobs")));
    }
}

#[test]
fn all_seven_reviewed_colors_reach_the_request() {
    let f = Flow::new(1);
    f.lock_palette(0);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    revise(&f, |data| {
        let width = data["width"].as_u64().unwrap() as usize;
        for (i, label) in data["r"].as_array_mut().unwrap().iter_mut().enumerate() {
            if *label != 0 {
                *label = json!(1 + (i % width) * 7 / width);
            }
        }
        data["regions"] = json!([]);
    });
    let colors: [[u8; 3]; 7] = [
        [180, 74, 115],
        [245, 154, 75],
        [224, 172, 92],
        [130, 195, 140],
        [85, 202, 201],
        [89, 144, 222],
        [155, 93, 218],
    ];
    revise(&f, |data| {
        let rows = data["regions"].as_array_mut().unwrap();
        assert_eq!(rows.len(), 7);
        for row in rows {
            row["resolved"] = json!(true);
            row["srgb"] = json!(colors[row["label"].as_u64().unwrap() as usize - 1]);
        }
    });
    capabilities(&f, "supported");
    let job = prepare(&f).remove(0);
    assert_geometry(&f, &job);
    assert_eq!(
        job.region_mappings
            .iter()
            .map(|m| m.srgb)
            .collect::<Vec<_>>(),
        colors
    );
    assert!(job.references.is_empty());
    assert!(begin(&f, &job).status.success());
}

#[test]
fn changing_both_prompt_copies_cannot_spend_an_attempt() {
    for (supported, assigned) in [
        ("supported", true),
        ("unsupported", true),
        ("supported", false),
    ] {
        let f = if assigned {
            unbound()
        } else {
            let flow = Flow::new(1);
            flow.lock_palette(0);
            flow.ok(["masks", "build", "--project", flow.project_arg()]);
            flow
        };
        capabilities(&f, supported);
        let mut job = prepare(&f).remove(0);
        let base = f.work.join("jobs");
        let request = base.join(format!("{}.json", job.render_job_id));
        let prompt = base.join(format!("{}.prompt.json", job.render_job_id));
        let request_bytes = fs::read(&request).unwrap();
        let prompt_bytes = fs::read(&prompt).unwrap();
        let mut pack: colorizer_host::PromptPack = read(&prompt);
        job.prompt_text = if assigned {
            pack.prompt.replace("[180,220,245]", "[20,30,40]")
        } else {
            assert!(job.region_mappings.is_empty());
            format!("{} Use a different color.", pack.prompt)
        };
        assert_ne!(job.prompt_text, pack.prompt);
        pack.prompt.clone_from(&job.prompt_text);
        write(&request, &job);
        write(&prompt, &pack);
        let before = saved_files(&base);
        let refused = begin(&f, &job);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stdout).contains("prepare a new job"));
        assert_eq!(before, saved_files(&base));
        fs::write(&request, request_bytes).unwrap();
        fs::write(&prompt, prompt_bytes).unwrap();
        assert!(begin(&f, &job).status.success());
    }
}

#[test]
fn automatic_protection_must_belong_to_the_accepted_revision() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    let manifest = f.work.join(format!("masks/{}.json", job.page_id));
    let saved = fs::read(&manifest).unwrap();
    let mut masks: MaskSet = serde_json::from_slice(&saved).unwrap();
    let auto = masks.auto_p_relpath.as_ref().unwrap();
    let copied = "masks/other-auto.png";
    fs::copy(f.work.join(auto.as_str()), f.work.join(copied)).unwrap();
    masks.auto_p_relpath = Some(colorizer_ir::RelativeWorkPath::new(copied).unwrap());
    write(&manifest, &masks);
    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let before = saved_files(&f.work.join("jobs"));
    let caps = read(f.temp.path().join("caps.json"));
    assert!(colorizer_host::begin_attempt(&root, &job.render_job_id, &caps).is_err());
    assert_eq!(before, saved_files(&f.work.join("jobs")));
    let mut changed: MaskSet = serde_json::from_slice(&saved).unwrap();
    changed.coverage.editable_ratio = 0.0;
    write(&manifest, &changed);
    assert!(colorizer_host::begin_attempt(&root, &job.render_job_id, &caps).is_err());
    let mut misbound: MaskSet = serde_json::from_slice(&saved).unwrap();
    fs::copy(
        f.work.join(misbound.p_relpath.as_str()),
        f.work.join(copied),
    )
    .unwrap();
    misbound.p_relpath = colorizer_ir::RelativeWorkPath::new(copied).unwrap();
    write(&manifest, &misbound);
    assert!(colorizer_host::begin_attempt(&root, &job.render_job_id, &caps).is_err());
    assert_eq!(before, saved_files(&f.work.join("jobs")));
    fs::write(manifest, saved).unwrap();
    assert!(colorizer_host::begin_attempt(&root, &job.render_job_id, &caps).is_ok());
}

fn submit_original(f: &Flow, job: &RenderJobRequest) {
    let response = begin(f, job);
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stdout)
    );
    let attempt: colorizer_ir::RenderAttempt = serde_json::from_slice(&response.stdout).unwrap();
    submit_result(f, job, &attempt);
}

fn submit_result(f: &Flow, job: &RenderJobRequest, attempt: &colorizer_ir::RenderAttempt) {
    let rel = "candidates/manual-review.png";
    let raster = f.work.join(rel);
    image::RgbaImage::from_pixel(
        job.source_dims[0],
        job.source_dims[1],
        image::Rgba([252, 255, 255, 255]),
    )
    .save(&raster)
    .unwrap();
    write(
        f.temp.path().join("accepted.json"),
        &json!({
            "schema_version":1, "render_job_id":job.render_job_id, "attempt_id":attempt.attempt_id,
            "outcome":"succeeded", "artifacts":[{"role":job.expected_role, "relpath":rel,
                "is_original":true, "sha256":Sha256Digest::from_file(raster).unwrap()}]
        }),
    );
    assert_eq!(
        f.ok([
            "jobs",
            "ingest",
            "--project",
            f.project_arg(),
            "--result",
            "accepted.json"
        ])["kind"],
        "candidate_ready"
    );
}

#[test]
fn a_same_revision_color_correction_selects_only_the_new_candidate() {
    let f = unbound();
    let old = prepare(&f).remove(0);
    submit_original(&f, &old);
    let before = saved_files(&f.work.join("jobs"));
    let path = f.work.join(format!("masks/{}.regions.json", old.page_id));
    let mut evidence: RegionEvidence = read(&path);
    evidence.regions[0].srgb = Some([220, 160, 80]);
    write(&path, &evidence);
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    let refused = run(f.temp.path(), args);
    assert!(!refused.status.success());
    assert_eq!(saved_files(&f.work.join("jobs")), before);
    assert!(f.project().pages[0].rendered_rev.is_none());
    let fresh = prepare(&f).remove(0);
    assert_ne!(fresh.render_job_id, old.render_job_id);
    assert_eq!(fresh.mask_rev, old.mask_rev);
    submit_original(&f, &fresh);
    f.ok(args);
    let proof: Value = read(
        f.work
            .join(format!("rendered/{}.evidence.json", old.page_id)),
    );
    assert_eq!(proof["source_render_job_id"], fresh.render_job_id);
}

#[test]
fn a_named_region_needs_the_current_palette_before_publishing_either_route() {
    for supported in ["supported", "unsupported"] {
        let f = Flow::new(1);
        f.lock_palette(1);
        f.build_masks(1);
        capabilities(&f, supported);
        let project = f.project();
        let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
        let style = read(f.work.join("style-lock.json"));
        let caps = read(f.temp.path().join("caps.json"));
        let file = f.work.join("color-bible.json");
        let bible: ColorBible = read(&file);
        let archive = f
            .work
            .join(format!("references/palette-{}.json", bible.revision));
        let prepare_api = || {
            colorizer_host::prepare_jobs(
                &project,
                &root,
                &caps,
                &bible,
                &style,
                colorizer_ir::ColorMode::SmoothField,
            )
        };
        let saved = fs::read(&file).unwrap();
        let before = saved_files(&f.work.join("jobs"));
        fs::remove_file(&file).unwrap();
        fs::remove_file(archive).unwrap();
        let error = prepare_api().unwrap_err();
        assert!(error.to_string().contains("current locked palette"));
        assert_eq!(saved_files(&f.work.join("jobs")), before);
        fs::write(&file, &saved).unwrap();
        let job = prepare_api().unwrap().remove(0);
        assert_eq!(job.region_mappings[0].swatch_key, "cloth.base");
        assert_eq!(
            job.region_mappings[0].target.is_some(),
            supported == "supported"
        );
        fs::remove_file(&file).unwrap();
        let reserve = || colorizer_host::begin_attempt(&root, &job.render_job_id, &caps);
        let prepared = saved_files(&f.work.join("jobs"));
        assert!(reserve().is_err());
        assert_eq!(saved_files(&f.work.join("jobs")), prepared);
        fs::write(file, saved).unwrap();
        reserve().unwrap();
    }
}

#[test]
fn in_memory_manual_colors_recheck_both_routes_before_reserving_an_attempt() {
    for supported in ["supported", "unsupported"] {
        let f = unbound();
        capabilities(&f, supported);
        let project = f.project();
        let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
        let style = read(f.work.join("style-lock.json"));
        let caps = read(f.temp.path().join("caps.json"));
        let palette = f.work.join("color-bible.json");
        let bible: ColorBible = read(&palette);
        fs::remove_file(palette).unwrap();
        let job = colorizer_host::prepare_jobs(
            &project,
            &root,
            &caps,
            &bible,
            &style,
            colorizer_ir::ColorMode::SmoothField,
        )
        .unwrap()
        .remove(0);
        assert_eq!(job.region_mappings.len(), 2);
        assert!(
            job.region_mappings
                .iter()
                .all(|mapping| mapping.target.is_some() == (supported == "supported"))
        );
        let reserve = || colorizer_host::begin_attempt(&root, &job.render_job_id, &caps);
        let before = saved_files(&f.work.join("jobs"));
        // An existing archive means this is a workspace with a missing current palette.
        let archive = f
            .work
            .join(format!("references/palette-{}.json", bible.revision));
        assert!(archive.is_file());
        assert!(reserve().is_err());
        fs::remove_file(archive).unwrap();

        let path = f.work.join(format!("masks/{}.regions.json", job.page_id));
        let saved = fs::read(&path).unwrap();
        let mut changed: RegionEvidence = serde_json::from_slice(&saved).unwrap();
        changed.regions[0].srgb = Some([200, 80, 110]);
        write(&path, &changed);
        let error = reserve().unwrap_err().to_string();
        assert!(error.contains("prepare a new job"), "{error}");
        assert_eq!(before, saved_files(&f.work.join("jobs")));
        fs::write(&path, saved).unwrap();
        reserve().unwrap();
    }
}

#[test]
fn changing_the_expected_role_cannot_bypass_spatial_admission() {
    let f = unbound();
    let mut job = prepare(&f).remove(0);
    let request = f.work.join(format!("jobs/{}.json", job.render_job_id));
    let prompt = f
        .work
        .join(format!("jobs/{}.prompt.json", job.render_job_id));
    let original = fs::read(&request).unwrap();
    let original_pack = fs::read(&prompt).unwrap();
    job.expected_role = colorizer_ir::ArtifactRole::PaletteSheet;
    for mapping in &mut job.region_mappings {
        mapping.target = None;
    }
    let pack = colorizer_host::build_prompt_pack(
        &job,
        colorizer_host::RouteSelection::SourceEditNativeMask,
    )
    .unwrap();
    job.prompt_text.clone_from(&pack.prompt);
    write(&request, &job);
    write(&prompt, &pack);
    let before = saved_files(&f.work.join("jobs"));
    assert!(!begin(&f, &job).status.success());
    assert_eq!(before, saved_files(&f.work.join("jobs")));
    fs::write(request, original).unwrap();
    fs::write(prompt, original_pack).unwrap();
    assert!(begin(&f, &job).status.success());
}

#[test]
fn palette_preparation_cannot_treat_missing_workspace_masks_as_an_empty_exchange() {
    let f = unbound();
    capabilities(&f, "unsupported");
    let job = prepare(&f).remove(0);
    let project = f.project();
    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let caps = read(f.temp.path().join("caps.json"));
    let bible = read(f.work.join("color-bible.json"));
    let style = read(f.work.join("style-lock.json"));
    let saved = saved_files(&f.work.join("jobs"));
    let manifest = f.work.join(format!("masks/{}.json", job.page_id));
    let evidence = f.work.join(format!("masks/{}.regions.json", job.page_id));
    let original_masks = fs::read(&manifest).unwrap();
    let original_rows = fs::read(&evidence).unwrap();
    fs::remove_file(&manifest).unwrap();
    fs::remove_file(&evidence).unwrap();
    assert!(
        colorizer_host::prepare_jobs(
            &project,
            &root,
            &caps,
            &bible,
            &style,
            colorizer_ir::ColorMode::SmoothField
        )
        .is_err()
    );
    let failed = run(
        f.temp.path(),
        [
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--mode",
            "smooth-field",
            "--capabilities",
            "caps.json",
        ],
    );
    assert!(!failed.status.success());
    assert!(!begin(&f, &job).status.success());
    assert_eq!(saved, saved_files(&f.work.join("jobs")));
    fs::write(manifest, original_masks).unwrap();
    fs::write(evidence, original_rows).unwrap();

    let census = f.work.join(format!("regions/{}.json", job.page_id));
    let geometry = fs::read(&census).unwrap();
    fs::remove_file(&census).unwrap();
    assert!(!begin(&f, &job).status.success());
    assert_eq!(saved, saved_files(&f.work.join("jobs")));
    fs::write(census, geometry).unwrap();
    assert_eq!(prepare(&f).remove(0), job);
    assert!(begin(&f, &job).status.success());
}

#[test]
fn an_old_result_with_a_swapped_region_target_cannot_displace_the_correct_one() {
    let f = unbound();
    let correct = prepare(&f).remove(0);
    let mut changed = correct.clone();
    // Keep two valid color rows, the original PNG digest and the same revision.
    // The first target now points to a pixel in the other region.
    let other = changed.region_mappings[1].target.as_ref().unwrap().interior;
    changed.region_mappings[0].target.as_mut().unwrap().interior = other;
    let old = store_historical_request(&f, changed);
    assert_ne!(old.render_job_id, correct.render_job_id);
    let caps = read(f.temp.path().join("caps.json"));
    let attempt =
        colorizer_ir::RenderAttempt::begin(&old, "attempt-0001".into(), 1, caps, &[]).unwrap();
    let history = f
        .work
        .join(format!("jobs/{}.attempts.json", old.render_job_id));
    write(&history, &[&attempt]);
    submit_result(&f, &old, &attempt);
    let saved = fs::read(&history).unwrap();
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    assert!(!run(f.temp.path(), args).status.success());
    assert!(f.project().pages[0].rendered_rev.is_none());
    submit_original(&f, &correct);
    f.ok(args);
    let proof: Value = read(
        f.work
            .join(format!("rendered/{}.evidence.json", correct.page_id)),
    );
    assert_eq!(proof["source_render_job_id"], correct.render_job_id);
    assert_eq!(fs::read(history).unwrap(), saved);
}

#[test]
fn altered_source_grid_or_partial_crop_cannot_spend_a_full_page_attempt() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    let request = f.work.join(format!("jobs/{}.json", job.render_job_id));
    let original = fs::read(&request).unwrap();
    let mut wider = job.clone();
    wider.source_dims[0] += 1;
    let mut cropped = job.clone();
    let [w, h] = cropped.source_dims;
    cropped.crop_rect = [1, 0, w - 1, h];
    cropped.transform =
        colorizer_ir::CoordinateTransform::uniform_scale_pad(w - 1, h, w, h).unwrap();
    for changed in [wider, cropped] {
        changed.validate().unwrap();
        write(&request, &changed);
        let before = saved_files(&f.work.join("jobs"));
        assert!(!begin(&f, &changed).status.success());
        let status = f.ok(["resume", "--project", f.project_arg()]);
        let reason = &status["recovery"]["blocked_job_reasons"][&job.render_job_id];
        assert!(
            reason.as_str().unwrap().contains("page geometry"),
            "{status}"
        );
        assert_eq!(before, saved_files(&f.work.join("jobs")));
    }
    fs::write(&request, original).unwrap();
    submit_original(&f, &job);
    let mut changed = job.clone();
    changed.source_dims[0] += 1;
    write(&request, &changed);
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    assert!(!run(f.temp.path(), args).status.success());
    assert!(f.project().pages[0].rendered_rev.is_none());
    // A second file carrying the same embedded ID must not supply the valid
    // metadata while the candidate loader reads the altered canonical job.
    let backup = f.work.join("jobs/backup.json");
    write(&backup, &job);
    let alias = run(f.temp.path(), args);
    assert!(!alias.status.success());
    assert!(String::from_utf8_lossy(&alias.stdout).contains("request filename"));
    assert!(f.project().pages[0].rendered_rev.is_none());
    fs::remove_file(backup).unwrap();
    write(&request, &job);
    f.ok(args);
}

#[test]
fn unscoped_numeric_aliases_bind_one_reviewed_label_and_preserve_older_work() {
    use colorizer_ir::{ReferenceBankFile, RegionAnchor, RegionId, RenderAttempt};

    let f = Flow::new(1);
    f.lock_palette(1);
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    let mut palette: ColorBible = read(f.work.join("color-bible.json"));
    for id in ["01", "1"] {
        palette.characters[0].anchors.push(RegionAnchor {
            scope: None,
            target_region_id: RegionId::new(id).unwrap(),
            reference_id: bank.records[0].ref_id.clone(),
            reference_crop: [0, 0, 32, 24],
            swatch_key: "cloth.base".into(),
            confidence: 1.0,
            verified: true,
        });
    }
    write(f.temp.path().join("bound.json"), &palette);
    f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--file",
        "bound.json",
        "--character",
        "character-1",
        "--state",
        "default",
    ]);
    f.build_masks(1);
    capabilities(&f, "supported");
    let mut caps: Value = read(f.temp.path().join("caps.json"));
    caps["max_references"] = json!(1);
    write(f.temp.path().join("caps.json"), &caps);

    let current = prepare(&f).remove(0);
    assert_geometry(&f, &current);
    assert_eq!(current.references.len(), 1);
    assert_eq!(current.region_mappings.len(), 1);
    assert_eq!(current.region_mappings[0].region_id.as_str(), "1");
    assert_eq!(prepare(&f).remove(0), current);

    // A pre-upgrade request used the original spelling and no location.
    let mut old = current.clone();
    old.region_mappings[0].region_id = RegionId::new("01").unwrap();
    old.region_mappings[0].target = None;
    let old = store_historical_request(&f, old);
    assert!(!begin(&f, &old).status.success());
    let attempt = RenderAttempt::begin(
        &old,
        "attempt-0001".into(),
        1,
        serde_json::from_value(caps).unwrap(),
        &[],
    )
    .unwrap();
    let history = f
        .work
        .join(format!("jobs/{}.attempts.json", old.render_job_id));
    write(&history, &[&attempt]);
    submit_result(&f, &old, &attempt);
    let prior = fs::read(&history).unwrap();
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    let proof = f
        .work
        .join(format!("rendered/{}.evidence.json", old.page_id));
    f.ok(args);
    assert_eq!(
        read::<Value>(&proof)["source_render_job_id"],
        old.render_job_id
    );
    submit_original(&f, &current);
    f.ok(args);
    assert_eq!(
        read::<Value>(&proof)["source_render_job_id"],
        current.render_job_id
    );
    assert_eq!(fs::read(&history).unwrap(), prior);
}
