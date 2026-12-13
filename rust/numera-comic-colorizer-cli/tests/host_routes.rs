#[path = "support/approved_appearance.rs"]
mod approved_appearance;
#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
#[cfg(target_os = "linux")]
#[path = "support/prepare_snapshot.rs"]
mod prepare_snapshot;
mod support;

use approved_appearance::{approve_appearance, saved_files};

use colorizer_ir::{
    ArtifactRole, ColorBible, JobState, ReferenceBankFile, ReferenceSourceType,
    ReferenceSubmission, RegionAnchor, RegionId, RelativeWorkPath, RenderAttempt, RenderJobRequest,
    ReviewStatus, Sha256Digest,
};
use flow::{Flow, write};
use serde_json::{Value, json};
use std::fs;
use support::{read, run};

fn capabilities(f: &Flow, source_edit: &str, max_references: Option<u32>) {
    write(
        f.temp.path().join("capabilities.json"),
        &json!({
            "schema_version": 1, "tool_identity": "offline.fixture",
            "observed_utc": "2026-01-01T00:00:00Z", "schema_evidence": "local fixture",
            "source_edit": source_edit, "max_references": max_references,
            "native_mask": "supported", "output_size_control": "supported",
            "original_retrieval": "supported", "seed_control": "unsupported",
            "async_jobs": "unsupported"
        }),
    );
}

fn plan(f: &Flow) -> Value {
    f.ok([
        "plan",
        "--project",
        f.project_arg(),
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ])
}

fn prepare(f: &Flow) -> Vec<RenderJobRequest> {
    serde_json::from_value(f.ok([
        "jobs",
        "prepare",
        "--project",
        f.project_arg(),
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ]))
    .unwrap()
}

fn bind_palette_reference(f: &Flow) {
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    let mut palette: ColorBible = read(f.work.join("color-bible.json"));
    palette.characters[0].anchors.push(RegionAnchor {
        scope: None,
        target_region_id: RegionId::new("1").unwrap(),
        reference_id: bank.records[0].ref_id.clone(),
        reference_crop: [0, 0, 32, 24],
        swatch_key: "cloth.base".into(),
        confidence: 1.0,
        verified: true,
    });
    write(f.temp.path().join("anchored-palette.json"), &palette);
    f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--file",
        "anchored-palette.json",
        "--character",
        "character-1",
        "--state",
        "default",
    ]);
}

#[test]
fn plan_counts_only_references_bound_to_the_locked_palette() {
    let f = Flow::new(1);
    f.lock_palette(1);
    bind_palette_reference(&f);
    f.build_masks(1);
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    let bound_id = bank.records[0].ref_id.clone();
    let mut unrelated = bank.records[0].clone();
    unrelated.ref_id = "unrelated-provisional".into();
    unrelated.local_relpath = RelativeWorkPath::new("references/unrelated.png").unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([12, 34, 56, 255]))
        .save(f.work.join(unrelated.local_relpath.as_str()))
        .unwrap();
    unrelated.sha256 =
        Sha256Digest::from_file(f.work.join(unrelated.local_relpath.as_str())).unwrap();
    unrelated.source_type = ReferenceSourceType::Provisional;
    unrelated.priority = 5;
    unrelated.status = ReviewStatus::Provisional;
    write(
        f.temp.path().join("unrelated-reference.json"),
        &ReferenceSubmission {
            schema_version: 1,
            records: vec![unrelated],
        },
    );
    f.ok([
        "references",
        "ingest",
        "--project",
        f.project_arg(),
        "--manifest",
        "unrelated-reference.json",
    ]);

    for (limit, expected_route) in [
        (Some(1), "source_edit_native_mask"),
        (Some(0), "awaiting_host_render"),
        (None, "awaiting_host_render"),
    ] {
        capabilities(&f, "supported", limit);
        assert_eq!(plan(&f)["route"], expected_route);
        let jobs = prepare(&f);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].references.len(), 1);
        assert_eq!(jobs[0].references[0].ref_id, bound_id);
        let prompt: Value = read(
            f.work
                .join(format!("jobs/{}.prompt.json", jobs[0].render_job_id)),
        );
        assert_eq!(prompt["route"], expected_route);
    }
}

#[test]
fn plan_before_palette_lock_has_no_bound_references() {
    let f = Flow::new(1);
    f.ok(["references", "discover", "--project", f.project_arg()]);
    capabilities(&f, "supported", Some(0));
    assert_eq!(plan(&f)["route"], "source_edit_native_mask");
    assert!(f.project().color_bible_rev.is_none());
}

#[test]
fn cast_attempt_stays_retryable_until_approval_is_replaced() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    write(
        f.temp.path().join("roster.json"),
        &json!({"schema_version": 1, "appearances": []}),
    );
    f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "roster.json",
    ]);
    let approve_current_cast = || {
        let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
        write(
            f.temp.path().join("approve.json"),
            &json!({
                "schema_version": 1, "packet_sha256": packet["packet_sha256"],
                "human_id": "fixture-reader", "decision": "accept", "evidence": "Explicit fixture approval."
            }),
        );
        f.ok([
            "cast",
            "human-approve",
            "--project",
            f.project_arg(),
            "--receipt",
            "approve.json",
        ]);
        packet["packet_sha256"].clone()
    };
    let initial_approval = approve_current_cast();
    capabilities(&f, "supported", Some(1));
    let job = prepare(&f).remove(0);
    let attempt = f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ]);
    write(
        f.temp.path().join("pending.json"),
        &json!({
            "schema_version": 1, "render_job_id": job.render_job_id,
            "attempt_id": attempt["attempt_id"], "outcome": "pending"
        }),
    );
    let registry = f.work.join("references/cast/registry.json");
    let bytes = fs::read(&registry).unwrap();
    fs::remove_file(&registry).unwrap();
    let command = [
        "jobs",
        "ingest",
        "--project",
        f.project_arg(),
        "--result",
        "pending.json",
    ];
    assert_eq!(f.ok(command)["kind"], "quarantined");
    fs::write(&registry, bytes).unwrap();
    assert_eq!(f.ok(command)["kind"], "state_updated");

    write(
        f.temp.path().join("roster.json"),
        &json!({
            "schema_version": 1, "appearances": [],
            "non_cast_props": [{"character_id": "lamp", "state_id": "lit"}]
        }),
    );
    f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "roster.json",
    ]);
    assert_ne!(approve_current_cast(), initial_approval);
    assert_eq!(f.ok(command)["kind"], "quarantined");
    let history: Vec<RenderAttempt> = read(
        f.work
            .join(format!("jobs/{}.attempts.json", job.render_job_id)),
    );
    assert_eq!(history[0].state, JobState::Quarantined);
}

#[test]
fn bad_locked_palette_inputs_do_not_replace_the_previous_plan() {
    let f = Flow::new(1);
    f.lock_palette(1);
    bind_palette_reference(&f);
    capabilities(&f, "supported", Some(1));
    assert_eq!(plan(&f)["route"], "source_edit_native_mask");
    let saved = fs::read(f.work.join("jobs/plan.json")).unwrap();
    let palette_path = f.work.join("color-bible.json");
    let palette_bytes = fs::read(&palette_path).unwrap();
    let mut palette: ColorBible = serde_json::from_slice(&palette_bytes).unwrap();
    let reject = || {
        let output = run(
            f.temp.path(),
            [
                "plan",
                "--project",
                f.project_arg(),
                "--capabilities",
                "capabilities.json",
                "--mode",
                "smooth-field",
            ],
        );
        assert!(
            !output.status.success(),
            "invalid bound inputs were planned: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(fs::read(f.work.join("jobs/plan.json")).unwrap(), saved);
    };
    fs::remove_file(&palette_path).unwrap();
    reject();
    palette.content_sha256 = Sha256Digest::from_bytes(b"changed palette");
    write(&palette_path, &palette);
    reject();
    fs::write(&palette_path, &palette_bytes).unwrap();
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    let reference_path = f.work.join(bank.records[0].local_relpath.as_str());
    let reference_bytes = fs::read(&reference_path).unwrap();
    fs::write(&reference_path, b"changed reference").unwrap();
    reject();
    fs::remove_file(&reference_path).unwrap();
    reject();
    fs::write(reference_path, reference_bytes).unwrap();
    assert_eq!(plan(&f)["route"], "source_edit_native_mask");
}

#[test]
fn palette_sheets_cannot_be_used_as_spatial_color_proposals() {
    for (source_edit, expected_role) in [
        ("unsupported", ArtifactRole::PaletteSheet),
        ("supported", ArtifactRole::ColorProposal),
    ] {
        let f = Flow::new(1);
        f.lock_palette(1);
        f.build_masks(1);
        capabilities(&f, source_edit, Some(1));
        let job = prepare(&f).remove(0);
        assert_eq!(job.expected_role, expected_role);
        let begin = [
            "jobs",
            "begin-attempt",
            "--project",
            f.project_arg(),
            "--job",
            &job.render_job_id,
            "--capabilities",
            "capabilities.json",
        ];
        let capability_path = f.temp.path().join("capabilities.json");
        let mut unproven: Value = read(&capability_path);
        unproven["original_retrieval"] = json!("unknown");
        write(&capability_path, &unproven);
        let result = run(f.temp.path(), begin);
        assert!(!result.status.success());
        assert!(
            !f.work
                .join(format!("jobs/{}.attempts.json", job.render_job_id))
                .exists()
        );
        capabilities(&f, source_edit, Some(1));
        let attempt: RenderAttempt = serde_json::from_value(f.ok(begin)).unwrap();
        let project = f.project();
        let page = &project.pages[0];
        let original = "candidates/host-original.png";
        image::RgbaImage::from_pixel(page.width, page.height, image::Rgba([252, 255, 255, 255]))
            .save(f.work.join(original))
            .unwrap();
        write(
            f.temp.path().join("result.json"),
            &json!({
                "schema_version": 1, "render_job_id": job.render_job_id,
                "attempt_id": attempt.attempt_id, "outcome": "succeeded",
                "artifacts": [{"relpath": original, "role": expected_role,
                    "sha256": Sha256Digest::from_file(f.work.join(original)).unwrap(),
                    "is_original": true}]
            }),
        );
        let receipt = f.ok([
            "jobs",
            "ingest",
            "--project",
            f.project_arg(),
            "--result",
            "result.json",
        ]);
        assert_eq!(receipt["kind"], "candidate_ready");
        let stored = f
            .work
            .join(receipt["data"]["artifact"]["relpath"].as_str().unwrap());
        let stored_bytes = fs::read(&stored).unwrap();
        let compose = [
            "compose",
            "--project",
            f.project_arg(),
            "--device",
            "cpu",
            "--mode",
            "smooth-field",
        ];
        if expected_role == ArtifactRole::PaletteSheet {
            let output = run(f.temp.path(), compose);
            assert!(
                !output.status.success(),
                "palette sheet was composed as a spatial proposal: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert_eq!(f.project(), project);
            assert!(
                !f.work
                    .join(format!("rendered/{}.png", page.page_id))
                    .exists()
            );
            assert_eq!(fs::read(&stored).unwrap(), stored_bytes);
            f.compose();
        } else {
            f.ok(compose);
        }
        assert!(
            f.work
                .join(format!("rendered/{}.png", page.page_id))
                .is_file()
        );
    }
}

fn prepare_manual_binding(f: &Flow) {
    f.lock_palette(1);
    bind_palette_reference(f);
    f.build_masks(1);
    capabilities(f, "supported", Some(1));
}

fn assert_unapproved_host_binding(output: std::process::Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && stdout.contains("character-1:default"),
        "unapproved manual binding must be refused: {stdout}"
    );
}

#[test]
fn host_preparation_rejects_a_manual_binding_outside_the_accepted_appearance() {
    let f = Flow::new(1);
    approve_appearance(&f, "summer");
    prepare_manual_binding(&f);
    let jobs = f.work.join("jobs");
    let before = saved_files(&jobs);
    let project = f.project();
    let registry = fs::read(f.work.join("references/cast/registry.json")).unwrap();

    let prepare = [
        "jobs",
        "prepare",
        "--project",
        f.project_arg(),
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ];
    let prepared = run(f.temp.path(), prepare);
    assert_unapproved_host_binding(prepared);
    assert_eq!(saved_files(&jobs), before);
    assert_eq!(f.project(), project);
    assert_eq!(
        fs::read(f.work.join("references/cast/registry.json")).unwrap(),
        registry
    );
}

fn archived_manual_job(f: &Flow) -> RenderJobRequest {
    prepare_manual_binding(f);
    let mut job = prepare(f).remove(0);
    assert_eq!(job.region_mappings.len(), 1);
    assert_eq!(job.region_mappings[0].state_id.as_deref(), Some("default"));
    assert!(job.region_mappings[0].materials.is_empty());
    // Model a retained pre-fix request prepared against this actual cast packet.
    // Keep the originally prepared job geometry, palette, reference and prompt.
    job.cast_approval_sha256 = Some(approve_appearance(f, "summer"));
    job.validate().unwrap();
    write(
        f.work.join(format!("jobs/{}.json", job.render_job_id)),
        &job,
    );
    job
}

#[test]
fn an_archived_unapproved_manual_binding_cannot_consume_a_host_attempt() {
    let f = Flow::new(1);
    let job = archived_manual_job(&f);
    let jobs = f.work.join("jobs");
    let before = saved_files(&jobs);
    let output = run(
        f.temp.path(),
        [
            "jobs",
            "begin-attempt",
            "--project",
            f.project_arg(),
            "--job",
            &job.render_job_id,
            "--capabilities",
            "capabilities.json",
        ],
    );
    assert_unapproved_host_binding(output);
    assert_eq!(saved_files(&jobs), before);
    assert!(
        !jobs
            .join(format!("{}.attempts.json", job.render_job_id))
            .exists()
    );
}

#[test]
fn the_accepted_manual_appearance_can_begin_a_host_attempt() {
    let f = Flow::new(1);
    let approved = approve_appearance(&f, "default");
    prepare_manual_binding(&f);
    assert_eq!(plan(&f)["route"], "source_edit_native_mask");
    let job = prepare(&f).remove(0);
    assert_eq!(job.cast_approval_sha256, Some(approved));
    assert_eq!(job.region_mappings.len(), 1);
    let mapping = &job.region_mappings[0];
    assert_eq!(mapping.character_id.as_deref(), Some("character-1"));
    assert_eq!(mapping.state_id.as_deref(), Some("default"));
    assert!(mapping.materials.is_empty());
    assert_eq!(mapping.srgb, [252, 255, 255]);
    let attempt = f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ]);
    assert_eq!(attempt["attempt_id"], "attempt-0001");
}

#[test]
fn later_immutable_conflict_preserves_the_host_batch_and_allows_retry() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    capabilities(&f, "supported", Some(1));
    let jobs = prepare(&f);
    assert_eq!(jobs.len(), 2);
    let directory = f.work.join("jobs");
    let expected = saved_files(&directory);
    for job in &jobs {
        fs::remove_file(directory.join(format!("{}.prompt.json", job.render_job_id))).unwrap();
    }
    fs::remove_file(directory.join(format!("{}.json", jobs[0].render_job_id))).unwrap();
    let retained = directory.join(format!("{}.json", jobs[1].render_job_id));
    let original = fs::read(&retained).unwrap();
    // The retained request is still readable, but its bytes differ from the immutable record.
    fs::write(&retained, serde_json::to_vec(&jobs[1]).unwrap()).unwrap();
    let before = saved_files(&directory);

    let output = run(
        f.temp.path(),
        [
            "jobs",
            "prepare",
            "--project",
            f.project_arg(),
            "--capabilities",
            "capabilities.json",
            "--mode",
            "smooth-field",
        ],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("immutable exchange file differs"),
        "{error}"
    );
    assert!(
        saved_files(&directory) == before,
        "failed batch published additional requests or prompts"
    );
    fs::write(retained, original).unwrap();
    for _ in 0..2 {
        assert_eq!(prepare(&f).len(), 2);
        assert!(
            saved_files(&directory) == expected,
            "retry changed immutable batch"
        );
    }
}

#[test]
fn non_executable_routes_and_invalid_observations_never_reserve_an_attempt() {
    let f = Flow::new(1);
    f.lock_palette(1);
    bind_palette_reference(&f);
    f.build_masks(1);
    capabilities(&f, "supported", Some(1));
    let caps_path = f.temp.path().join("capabilities.json");
    let good: Value = read(&caps_path);
    let executable = prepare(&f).remove(0);
    let begin = |id: &str| {
        run(
            f.temp.path(),
            [
                "jobs",
                "begin-attempt",
                "--project",
                f.project_arg(),
                "--job",
                id,
                "--capabilities",
                "capabilities.json",
            ],
        )
    };
    let snapshot = f.work.join("host-capabilities.json");
    let original_snapshot = std::fs::read(&snapshot).ok();
    for (field, value) in [
        ("max_references", json!(0)),
        ("max_references", Value::Null),
        ("source_edit", json!("unknown")),
        ("original_retrieval", json!("unknown")),
        ("original_retrieval", json!("unsupported")),
    ] {
        let mut caps = good.clone();
        caps[field] = value;
        write(&caps_path, &caps);
        assert_eq!(plan(&f)["route"], "awaiting_host_render");
        let job = prepare(&f).remove(0);
        let id = &job.render_job_id;
        let recovery = &f.ok(["resume", "--project", f.project_arg()])["recovery"];
        assert!(
            recovery["blocked_job_ids"]
                .as_array()
                .unwrap()
                .contains(&json!(id))
        );
        assert!(!begin(id).status.success());
        assert!(!f.work.join(format!("jobs/{id}.attempts.json")).exists());
        assert_eq!(std::fs::read(&snapshot).ok(), original_snapshot);
    }
    for (field, value) in [
        ("tool_identity", " "),
        ("schema_evidence", " "),
        ("observed_utc", "2026-11-28T00:00:00"),
        ("observed_utc", "yesterdayZ"),
    ] {
        let mut caps = good.clone();
        caps[field] = json!(value);
        write(&caps_path, &caps);
        assert!(!begin(&executable.render_job_id).status.success());
        assert!(
            !f.work
                .join(format!("jobs/{}.attempts.json", executable.render_job_id))
                .exists()
        );
        assert_eq!(std::fs::read(&snapshot).ok(), original_snapshot);
    }
    write(&caps_path, &good);
    assert!(begin(&executable.render_job_id).status.success());
    let next = f.ok(["status", "--project", f.project_arg()]);
    assert_eq!(
        next["recovery"]["reconcile_attempts"][0]["render_job_id"],
        executable.render_job_id
    );
}

#[test]
fn separate_anchor_reference_must_be_reviewed_for_the_same_appearance() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported", Some(2));
    let bible_path = f.work.join("color-bible.json");
    let bank_path = f.work.join("references/bank.json");
    let mut bank: ReferenceBankFile = read(&bank_path);
    let mut extra = bank.records[0].clone();
    let separate_file = f.work.join("references/anchor-only.png");
    let anchor_bytes = fs::read(f.work.join(extra.local_relpath.as_str())).unwrap();
    fs::write(&separate_file, &anchor_bytes).unwrap();
    extra.local_relpath =
        colorizer_ir::RelativeWorkPath::new("references/anchor-only.png").unwrap();
    extra.ref_id = "anchor-only".into();
    extra.character_id = Some("character-1".into());
    extra.state_id = Some("default".into());
    extra.part = Some("cloth.base".into());
    bank.records.push(extra.clone());
    write(&bank_path, &bank);
    let mut proposal: ColorBible = read(&bible_path);
    proposal.characters[0].anchors.push(RegionAnchor {
        scope: None,
        target_region_id: RegionId::new("1").unwrap(),
        reference_id: extra.ref_id.clone(),
        reference_crop: [0, 0, 1, 1],
        swatch_key: "cloth.base".into(),
        confidence: 1.0,
        verified: true,
    });
    write(f.temp.path().join("review.json"), &proposal);
    let revise = [
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--character",
        "character-1",
        "--state",
        "default",
        "--file",
        "review.json",
    ];
    let before = fs::read(&bible_path).unwrap();
    for field in ["status", "character", "state", "part"] {
        let mut wrong = extra.clone();
        match field {
            "status" => wrong.status = ReviewStatus::Provisional,
            "character" => wrong.character_id = Some("other".into()),
            "state" => wrong.state_id = Some("other".into()),
            _ => wrong.part = Some("other".into()),
        }
        *bank.records.last_mut().unwrap() = wrong;
        write(&bank_path, &bank);
        let output = run(f.temp.path(), revise);
        assert!(!output.status.success(), "accepted {field}");
        assert_eq!(fs::read(&bible_path).unwrap(), before);
        assert_eq!(f.project().color_bible_rev, Some(1));
    }
    *bank.records.last_mut().unwrap() = extra;
    write(&bank_path, &bank);
    fs::write(&separate_file, b"changed anchor-only backing file").unwrap();
    assert!(!run(f.temp.path(), revise).status.success());
    assert_eq!(fs::read(&bible_path).unwrap(), before);
    fs::write(&separate_file, anchor_bytes).unwrap();
    f.ok(revise);
    assert_eq!(plan(&f)["route"], "source_edit_native_mask");
    let job = prepare(&f).remove(0);
    let plan_path = f.work.join("jobs/plan.json");
    let saved = fs::read(&plan_path).unwrap();
    bank.records.last_mut().unwrap().state_id = Some("winter".into());
    write(&bank_path, &bank);
    let output = run(
        f.temp.path(),
        [
            "plan",
            "--project",
            f.project_arg(),
            "--capabilities",
            "capabilities.json",
            "--mode",
            "smooth-field",
        ],
    );
    assert!(!output.status.success());
    assert_eq!(fs::read(&plan_path).unwrap(), saved);
    let attempt = [
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ];
    let attempt_path = f
        .work
        .join(format!("jobs/{}.attempts.json", job.render_job_id));
    let observation = f.work.join("host-capabilities.json");
    let prior_observation = fs::read(&observation).ok();
    for command in ["status", "resume"] {
        let response = f.ok([command, "--project", f.project_arg()]);
        let recovery = &response["recovery"];
        assert!(recovery["blocked_job_reasons"][job.render_job_id.as_str()].is_string());
        assert!(
            !recovery["ready_job_ids"]
                .as_array()
                .unwrap()
                .contains(&json!(job.render_job_id))
        );
    }
    assert!(!run(f.temp.path(), attempt).status.success());
    assert!(!attempt_path.exists());
    assert_eq!(fs::read(&observation).ok(), prior_observation);
    bank.records.last_mut().unwrap().state_id = Some("default".into());
    write(&bank_path, &bank);
    let restored = f.ok(["status", "--project", f.project_arg()]);
    assert!(
        restored["recovery"]["ready_job_ids"]
            .as_array()
            .unwrap()
            .contains(&json!(job.render_job_id))
    );
    assert_eq!(f.ok(attempt)["attempt_id"], "attempt-0001");
}

#[test]
fn accepted_local_pages_keep_outstanding_host_attempts_reconcilable() {
    for outcome in ["failed", "cancelled", "succeeded"] {
        let f = Flow::new(1);
        f.lock_palette(1);
        f.build_masks(1);
        capabilities(&f, "supported", Some(1));
        let job = prepare(&f).remove(0);
        let p = f.project_arg();
        let attempt = f.ok([
            "jobs",
            "begin-attempt",
            "--project",
            p,
            "--job",
            &job.render_job_id,
            "--capabilities",
            "capabilities.json",
        ]);
        let status = |outcome: &str| {
            let mut result = json!({
                "schema_version": 1,
                "render_job_id": job.render_job_id,
                "attempt_id": attempt["attempt_id"],
                "outcome": outcome,
            });
            if matches!(outcome, "partial" | "succeeded") {
                let page = &f.project().pages[0];
                let original = "candidates/alternate.png";
                image::RgbaImage::from_pixel(
                    page.width,
                    page.height,
                    image::Rgba([249, 255, 255, 255]),
                )
                .save(f.work.join(original))
                .unwrap();
                result["artifacts"] = json!([{
                    "relpath": original, "role": job.expected_role, "is_original": true,
                    "sha256": Sha256Digest::from_file(f.work.join(original)).unwrap()
                }]);
            }
            write(f.temp.path().join("result.json"), &result);
            f.ok(["jobs", "ingest", "--project", p, "--result", "result.json"])
        };
        assert_eq!(status("outcome_unknown")["kind"], "state_updated");
        f.compose();
        f.review();
        let before = f.project();
        let accepted = saved_files(&f.work.join("rendered"));
        let ledger = fs::read(f.work.join("review/ledger.json")).unwrap();
        let check = |pending: bool| {
            for command in ["status", "resume"] {
                let summary = f.ok([command, "--project", p]);
                let recovery = &summary["recovery"];
                let unresolved = if pending {
                    json!([{"render_job_id": job.render_job_id, "attempt_id": attempt["attempt_id"]}])
                } else {
                    json!([])
                };
                assert_eq!(recovery["reconcile_attempts"], unresolved);
                assert_eq!(recovery["ready_job_ids"], json!([]));
                assert_eq!(recovery["blocked_job_ids"], json!([]));
                assert_eq!(recovery["accepted_pages"], json!([job.page_id]));
            }
        };
        check(true);
        assert_eq!(status("pending")["kind"], "state_updated");
        if outcome == "succeeded" {
            assert_eq!(status("partial")["kind"], "candidate_ready");
            check(true);
            assert_eq!(status(outcome)["kind"], "candidate_ready");
        } else {
            assert_eq!(status(outcome)["kind"], "state_updated");
        }
        check(false);
        let history: Vec<RenderAttempt> = read(
            f.work
                .join(format!("jobs/{}.attempts.json", job.render_job_id)),
        );
        let expected = match outcome {
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Validated,
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].state, expected);
        assert_eq!(f.project(), before);
        assert_eq!(saved_files(&f.work.join("rendered")), accepted);
        assert_eq!(fs::read(f.work.join("review/ledger.json")).unwrap(), ledger);
        f.ok(["export", "--project", p, "--out", "local.cbz"]);
    }
}
