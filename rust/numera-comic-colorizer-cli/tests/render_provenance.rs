#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use std::{fs, path::PathBuf};

use colorizer_ir::{
    ArtifactRole, ColorBible, CoordinateTransform, ReferenceBankFile, RegionAnchor, RegionId,
    RenderAttempt, RenderJobRequest, Sha256Digest, TransformKind, ValidatedCandidate,
};
use flow::{Flow, write};
use serde_json::{Value, json};
use support::{read, run};

fn configured_flow(pages: usize) -> Flow {
    let f = Flow::new(pages);
    f.lock_palette(pages);
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    for index in 0..pages {
        let mut palette: ColorBible = read(f.work.join("color-bible.json"));
        let character = &mut palette.characters[index];
        character.anchors.push(RegionAnchor {
            scope: None,
            target_region_id: RegionId::new("1").unwrap(),
            reference_id: bank.records[0].ref_id.clone(),
            reference_crop: [0, 0, 32, 24],
            swatch_key: "cloth.base".into(),
            confidence: 1.0,
            verified: true,
        });
        let character_id = character.character_id.clone();
        write(f.temp.path().join("anchored-palette.json"), &palette);
        f.ok([
            "palette",
            "revise",
            "--project",
            f.project_arg(),
            "--file",
            "anchored-palette.json",
            "--character",
            &character_id,
            "--state",
            "default",
        ]);
    }
    f.build_masks(pages);
    f
}

fn prepare(f: &Flow, source_edit: &str, native_mask: &str) -> Vec<RenderJobRequest> {
    prepare_with_target(f, source_edit, native_mask, None)
}

fn prepare_with_target(
    f: &Flow,
    source_edit: &str,
    native_mask: &str,
    target_size: Option<&str>,
) -> Vec<RenderJobRequest> {
    write(
        f.temp.path().join("capabilities.json"),
        &json!({
            "schema_version": 1, "tool_identity": "offline.provenance-fixture",
            "observed_utc": "2026-01-01T00:00:00Z", "schema_evidence": "local fixture",
            "source_edit": source_edit, "max_references": 1,
            "native_mask": native_mask, "output_size_control": "supported",
            "original_retrieval": "supported", "seed_control": "unsupported",
            "async_jobs": "unsupported"
        }),
    );
    let prepared = match target_size {
        Some(size) => f.ok([
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--capabilities",
            "capabilities.json",
            "--mode",
            "smooth-field",
            "--target-size",
            size,
        ]),
        None => f.ok([
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--capabilities",
            "capabilities.json",
            "--mode",
            "smooth-field",
        ]),
    };
    serde_json::from_value(prepared).unwrap()
}

fn ingest(f: &Flow, job: &RenderJobRequest) -> ValidatedCandidate {
    ingest_with_transform(f, job, None)
}

fn ingest_with_transform(
    f: &Flow,
    job: &RenderJobRequest,
    declared_transform: Option<&CoordinateTransform>,
) -> ValidatedCandidate {
    assert_eq!(job.references.len(), 1);
    let attempt: RenderAttempt = serde_json::from_value(f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ]))
    .unwrap();
    let original = "host-original.png";
    let transform = declared_transform.unwrap_or(&job.transform);
    image::RgbaImage::from_pixel(
        transform.dst_width,
        transform.dst_height,
        image::Rgba([252, 255, 255, 255]),
    )
    .save(f.work.join(original))
    .unwrap();
    let mut result = json!({
        "schema_version": 1, "render_job_id": job.render_job_id,
        "attempt_id": attempt.attempt_id, "outcome": "succeeded",
        "artifacts": [{"relpath": original, "role": job.expected_role,
            "sha256": Sha256Digest::from_file(f.work.join(original)).unwrap(),
            "is_original": true}]
    });
    if let Some(transform) = declared_transform {
        result["declared_transform"] = serde_json::to_value(transform).unwrap();
    }
    write(f.temp.path().join("result.json"), &result);
    let receipt = f.ok([
        "jobs",
        "ingest",
        "--project",
        f.project_arg(),
        "--result",
        "result.json",
    ]);
    assert_eq!(receipt["kind"], "candidate_ready");
    serde_json::from_value(receipt["data"].clone()).unwrap()
}

fn compose(f: &Flow) {
    f.ok([
        "compose",
        "--project",
        f.project_arg(),
        "--device",
        "cpu",
        "--mode",
        "smooth-field",
    ]);
}

fn host_render(pages: usize) -> (Flow, Vec<RenderJobRequest>) {
    let f = configured_flow(pages);
    let jobs = prepare(&f, "supported", "supported");
    assert_eq!(jobs.len(), pages);
    for job in &jobs {
        assert_eq!(job.expected_role, ArtifactRole::ColorProposal);
        ingest(&f, job);
    }
    compose(&f);
    (f, jobs)
}

fn evidence_path(f: &Flow, job: &RenderJobRequest) -> PathBuf {
    f.work
        .join(format!("rendered/{}.evidence.json", job.page_id))
}

fn legacy_evidence(f: &Flow, job: &RenderJobRequest) {
    let path = evidence_path(f, job);
    let mut evidence: Value = read(&path);
    let fields = evidence.as_object_mut().unwrap();
    fields.remove("source_render_job_id");
    fields.remove("source_attempt_id");
    write(path, &evidence);
}

fn hide_job(f: &Flow, job: &RenderJobRequest) -> Vec<(PathBuf, Vec<u8>)> {
    fs::read_dir(f.work.join("jobs"))
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .unwrap()
                .starts_with(&format!("{}.", job.render_job_id))
        })
        .map(|entry| {
            let path = entry.path();
            let bytes = fs::read(&path).unwrap();
            fs::remove_file(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn restore_job(files: Vec<(PathBuf, Vec<u8>)>) {
    for (path, bytes) in files {
        fs::write(path, bytes).unwrap();
    }
}

fn assert_publication(f: &Flow, job: &RenderJobRequest, allowed: bool, output: &str) {
    let qa = f.ok([
        "qa",
        "check",
        "--project",
        f.project_arg(),
        "--page",
        job.page_id.as_str(),
    ]);
    let exported = run(
        f.temp.path(),
        [
            "export",
            "--project",
            f.project_arg(),
            "--out",
            output,
            "--format",
            "cbz",
        ],
    );
    assert_eq!(
        (
            qa[0]["passed"].as_bool().unwrap(),
            exported.status.success()
        ),
        (allowed, allowed),
        "QA: {qa}; export: {} {}",
        String::from_utf8_lossy(&exported.stdout),
        String::from_utf8_lossy(&exported.stderr)
    );
    assert_eq!(f.temp.path().join(output).is_file(), allowed);
    if !allowed {
        assert!(
            qa[0]["hard_gate_failures"]
                .as_array()
                .unwrap()
                .iter()
                .any(|failure| failure["code"] == "STALE_RECEIPT")
        );
    }
}

fn reference_mutation_is_revalidated(kind: &str) {
    let (f, jobs) = host_render(1);
    let job = &jobs[0];
    f.review();
    let page = f.project().pages[0].clone();
    let render = f.work.join(format!("rendered/{}.png", page.page_id));
    let rendered = fs::read(&render).unwrap();
    let evidence = fs::read(evidence_path(&f, job)).unwrap();
    let reference = f.work.join(job.references[0].relpath.as_str());
    let original = fs::read(&reference).unwrap();
    match kind {
        "changed" => fs::write(&reference, b"changed bound host reference").unwrap(),
        "missing" => fs::remove_file(&reference).unwrap(),
        "directory" => {
            fs::remove_file(&reference).unwrap();
            fs::create_dir(&reference).unwrap();
        }
        _ => unreachable!(),
    }
    assert_publication(&f, job, false, "blocked.cbz");
    if kind == "directory" {
        fs::remove_dir(&reference).unwrap();
    }
    fs::write(reference, original).unwrap();
    assert_publication(&f, job, true, "restored.cbz");
    assert_eq!(f.project().pages[0], page);
    assert_eq!(fs::read(render).unwrap(), rendered);
    assert_eq!(fs::read(evidence_path(&f, job)).unwrap(), evidence);
}

#[test]
fn changed_host_reference_blocks_saved_render_and_exact_restore_recovers() {
    reference_mutation_is_revalidated("changed");
}

#[test]
fn missing_host_reference_blocks_saved_render_and_exact_restore_recovers() {
    reference_mutation_is_revalidated("missing");
}

#[test]
fn non_file_host_reference_blocks_saved_render_and_exact_restore_recovers() {
    reference_mutation_is_revalidated("directory");
}

#[test]
fn unique_legacy_spatial_receipt_preserves_review_and_archived_only_ingestion() {
    let (f, jobs) = host_render(1);
    let job = &jobs[0];
    legacy_evidence(&f, job);
    f.review();
    let ledger = fs::read(f.work.join("review/ledger.json")).unwrap();
    fs::remove_file(
        f.work
            .join(format!("jobs/{}.candidate.json", job.render_job_id)),
    )
    .unwrap();
    assert_publication(&f, job, true, "legacy.cbz");
    assert_eq!(fs::read(f.work.join("review/ledger.json")).unwrap(), ledger);
}

#[test]
fn scaled_host_originals_preserve_publication_for_both_transform_routes() {
    let transform = CoordinateTransform {
        kind: TransformKind::UniformScalePad,
        src_width: 32,
        src_height: 24,
        dst_width: 48,
        dst_height: 48,
        pad_left: 0,
        pad_top: 6,
        scale_x: 1.5,
        scale_y: 1.5,
    };
    for declare_in_result in [false, true] {
        let f = configured_flow(1);
        let jobs = prepare_with_target(
            &f,
            "supported",
            "supported",
            (!declare_in_result).then_some("48x48"),
        );
        assert_eq!(jobs.len(), 1);
        let job = &jobs[0];
        assert_eq!(job.expected_role, ArtifactRole::ColorProposal);
        if declare_in_result {
            assert_eq!(job.transform.kind, TransformKind::Identity);
        } else {
            assert_eq!(job.transform, transform);
        }
        let candidate = ingest_with_transform(&f, job, declare_in_result.then_some(&transform));
        assert_eq!(
            candidate.declared_transform.as_ref(),
            declare_in_result.then_some(&transform)
        );
        compose(&f);
        if declare_in_result {
            // Exercise schema-1 fallback before review binds the legacy digest.
            legacy_evidence(&f, job);
        }
        f.review();
        assert_publication(&f, job, true, "scaled.cbz");
        let evidence: Value = read(evidence_path(&f, job));
        if declare_in_result {
            assert!(evidence.get("source_render_job_id").is_none());
            assert!(evidence.get("source_attempt_id").is_none());
        } else {
            assert_eq!(evidence["source_render_job_id"], job.render_job_id);
            assert_eq!(evidence["source_attempt_id"], candidate.attempt_id);
        }
    }
}

#[test]
fn saved_legacy_palette_sheet_render_is_not_spatial_provenance() {
    let f = configured_flow(1);
    let palette_job = prepare(&f, "unsupported", "unsupported").remove(0);
    assert_eq!(palette_job.expected_role, ArtifactRole::PaletteSheet);
    let palette_candidate = ingest(&f, &palette_job);
    let palette_files = hide_job(&f, &palette_job);
    let spatial_job = prepare(&f, "supported", "supported").remove(0);
    let spatial_candidate = ingest(&f, &spatial_job);
    assert_eq!(palette_candidate.sha256, spatial_candidate.sha256);
    assert_eq!(
        palette_candidate.artifact.relpath,
        spatial_candidate.artifact.relpath
    );
    compose(&f);
    legacy_evidence(&f, &spatial_job);
    f.review();

    // The former selector passed these identical full-page palette bytes into the
    // same compositor. Keep its actual palette-only exchange and its schema-1
    // path/hash evidence, rendered pixels, layer, and accepted review unchanged.
    // A spatial receipt is used only to produce those saved artifacts with the
    // corrected CLI, and is absent when the publication assertions execute.
    hide_job(&f, &spatial_job);
    restore_job(palette_files);
    assert_publication(&f, &palette_job, false, "legacy-palette.cbz");
    let reopen = f.ok([
        "repair",
        "reopen",
        "--project",
        f.project_arg(),
        "--page",
        palette_job.page_id.as_str(),
    ]);
    assert_eq!(reopen["reopened"], true);
    assert!(f.project().pages[0].rendered_rev.is_none());
    f.ok([
        "compose",
        "--project",
        f.project_arg(),
        "--device",
        "cpu",
        "--mode",
        "region-flat",
    ]);
    f.review();
    assert_publication(&f, &palette_job, true, "reopened.cbz");
}

#[test]
fn ambiguous_legacy_original_cannot_choose_between_matching_host_jobs() {
    let f = configured_flow(1);
    let original = prepare(&f, "supported", "supported").remove(0);
    ingest(&f, &original);
    let alternate = prepare(&f, "supported", "unsupported").remove(0);
    assert_ne!(original.render_job_id, alternate.render_job_id);
    ingest(&f, &alternate);
    let alternate_files = hide_job(&f, &alternate);
    compose(&f);
    legacy_evidence(&f, &original);
    f.review();
    restore_job(alternate_files);
    assert_publication(&f, &original, false, "ambiguous.cbz");
}

#[test]
fn explicit_original_binding_survives_another_job_with_identical_image_bytes() {
    let f = configured_flow(1);
    let original = prepare(&f, "supported", "supported").remove(0);
    let candidate = ingest(&f, &original);
    let alternate = prepare(&f, "supported", "unsupported").remove(0);
    let other = ingest(&f, &alternate);
    assert_eq!(candidate.sha256, other.sha256);
    let alternate_files = hide_job(&f, &alternate);
    compose(&f);
    f.review();
    restore_job(alternate_files);
    let evidence: Value = read(evidence_path(&f, &original));
    assert_eq!(evidence["source_render_job_id"], original.render_job_id);
    assert_eq!(evidence["source_attempt_id"], candidate.attempt_id);
    assert_publication(&f, &original, true, "exact-original.cbz");
}

#[test]
fn unrelated_palette_revision_preserves_older_host_render_for_unaffected_page() {
    let (f, jobs) = host_render(2);
    f.review();
    let project = f.project();
    let unaffected = project.pages[1].clone();
    let job = jobs
        .iter()
        .find(|job| job.page_id == unaffected.page_id)
        .unwrap();
    let render = f.work.join(format!("rendered/{}.png", unaffected.page_id));
    let rendered = fs::read(&render).unwrap();
    let evidence = fs::read(evidence_path(&f, job)).unwrap();
    f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--character",
        "character-1",
        "--state",
        "default",
        "--swatch",
        "cloth.base=FDFFFF",
    ]);
    assert!(f.project().color_bible_rev.unwrap() > job.palette_rev);
    let qa = f.ok([
        "qa",
        "check",
        "--project",
        f.project_arg(),
        "--page",
        unaffected.page_id.as_str(),
    ]);
    assert_eq!(qa[0]["passed"], true, "{qa}");
    assert_eq!(f.project().pages[1], unaffected);
    assert_eq!(fs::read(render).unwrap(), rendered);
    assert_eq!(fs::read(evidence_path(&f, job)).unwrap(), evidence);
}

#[path = "support/projected_host.rs"]
mod projected_host;
