#![forbid(unsafe_code)]

use colorizer_host::{
    begin_attempt, generate_exchange_examples, ingest_result, load_eligible_candidate,
    prepare_jobs, prepare_jobs_with_target_size, verify_render_ingestion,
};
use colorizer_ir::*;
use serde::de::DeserializeOwned;
use std::{fs, path::Path};

struct Exchange {
    temp: tempfile::TempDir,
    root: WorkRoot,
    job: RenderJobRequest,
    first: RenderAttempt,
    result: RenderJobResult,
}

impl Exchange {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        generate_exchange_examples(temp.path()).unwrap();
        Self {
            root: WorkRoot::open(temp.path()).unwrap(),
            job: read(temp.path(), "request.json"),
            first: read(temp.path(), "attempt.json"),
            result: read(temp.path(), "result.json"),
            temp,
        }
    }

    fn begin(&self) -> ColorizerResult<RenderAttempt> {
        begin_attempt(
            &self.root,
            &self.job.render_job_id,
            &self.first.capabilities,
        )
    }

    fn ingest(&self, result: &RenderJobResult) -> IngestOutcome {
        ingest_result(&self.root, result).unwrap()
    }

    fn close(&self, outcome: ResultOutcome) {
        let mut result = self.result.clone();
        result.outcome = outcome;
        result.artifacts.clear();
        assert_eq!(self.ingest(&result), IngestOutcome::StateUpdated);
    }

    fn history(&self) -> Vec<RenderAttempt> {
        read(
            self.root.path(),
            &format!("jobs/{}.attempts.json", self.job.render_job_id),
        )
    }

    fn eligible(&self) -> Option<ValidatedCandidate> {
        load_eligible_candidate(&self.root, &self.job.render_job_id).unwrap()
    }

    fn active_path(&self) -> std::path::PathBuf {
        self.root
            .path()
            .join(format!("jobs/{}.candidate.json", self.job.render_job_id))
    }

    fn attempt_receipt(&self, attempt_id: &str) -> ValidatedCandidate {
        read(
            self.root.path(),
            &format!(
                "jobs/{}.{attempt_id}.candidate.json",
                self.job.render_job_id
            ),
        )
    }

    fn project(&self) -> Project {
        load_project(&self.root).unwrap()
    }

    fn with_second_page(mut self) -> Self {
        let mut project = self.project();
        let second = self.second_page(&mut project);
        project.pages.push(second);
        project.source_spec.kind = SourceKind::Folder;
        project.revision = 0;
        let root = WorkRoot::create(self.temp.path().join("two-pages")).unwrap();
        for dir in ["jobs", "originals", "source", "candidates"] {
            for entry in fs::read_dir(self.root.path().join(dir)).unwrap() {
                let entry = entry.unwrap();
                fs::copy(entry.path(), root.path().join(dir).join(entry.file_name())).unwrap();
            }
        }
        commit_project(&root, &project).unwrap();
        self.root = root;
        self
    }

    fn with_reference(mut self) -> Self {
        let reference = RelativeWorkPath::new("references/approved.png").unwrap();
        fs::copy(
            self.root
                .resolve(&self.result.artifacts[0].relpath)
                .unwrap(),
            self.root.resolve(&reference).unwrap(),
        )
        .unwrap();
        let record = ReferenceRecord {
            part: None,
            ref_id: "approved-cover".into(),
            sha256: Sha256Digest::from_file(self.root.resolve(&reference).unwrap()).unwrap(),
            local_relpath: reference,
            source_type: ReferenceSourceType::LocalColoredPage,
            priority: 1,
            source_page_url: None,
            image_url_sanitized: None,
            retrieved_utc: "2026-01-01T00:00:00Z".into(),
            attribution: None,
            crop_rect: None,
            series_edition: None,
            character_id: Some("hero".into()),
            state_id: Some("default".into()),
            lighting_note: None,
            status: ReviewStatus::Approved,
        };
        let bank = ReferenceBankFile {
            schema_version: SCHEMA_VERSION,
            records: vec![record],
        };
        fs::write(
            self.root.path().join("references/bank.json"),
            serde_json::to_vec(&bank).unwrap(),
        )
        .unwrap();
        let mut palette: ColorBible = read(self.temp.path(), "palette.json");
        palette.characters.push(CharacterState {
            character_id: "hero".into(),
            state_id: "default".into(),
            aliases: vec![],
            distinguishing_features: vec![],
            swatches: [(
                "cloth".into(),
                ColorSwatch {
                    materials: vec![],
                    key: "cloth".into(),
                    srgb: [220, 150, 105],
                    linear_rgb: [0.1; 3],
                    oklab: [0.1; 3],
                    evidence_ids: vec!["approved-cover".into()],
                    version: 1,
                    status: ReviewStatus::Approved,
                },
            )]
            .into(),
            anchors: vec![RegionAnchor {
                scope: None,
                target_region_id: RegionId::new("cloth").unwrap(),
                reference_id: "approved-cover".into(),
                reference_crop: [0, 0, 4, 4],
                swatch_key: "cloth".into(),
                confidence: 1.0,
                verified: true,
            }],
        });
        palette.content_sha256 = Sha256Digest::from_bytes(
            &serde_json::to_vec(&(palette.revision, &palette.characters)).unwrap(),
        );
        let mut caps = self.first.capabilities.clone();
        caps.max_references = Some(1);
        self.job = prepare_jobs(
            &self.project(),
            &self.root,
            &caps,
            &palette,
            &read(self.temp.path(), "style.json"),
            self.job.mode,
        )
        .unwrap()
        .remove(0);
        self.first = begin_attempt(&self.root, &self.job.render_job_id, &caps).unwrap();
        self.result.render_job_id = self.job.render_job_id.clone();
        self.result.attempt_id = self.first.attempt_id.clone();
        self
    }

    fn second_page(&self, project: &mut Project) -> Page {
        let mut page = project.pages[0].clone();
        page.page_id = PageId::new("page-2").unwrap();
        page.source_order = 1;
        page.canonical_relpath = RelativeWorkPath::new("source/page-2.png").unwrap();
        fs::copy(
            self.root
                .resolve(&project.pages[0].canonical_relpath)
                .unwrap(),
            self.root.resolve(&page.canonical_relpath).unwrap(),
        )
        .unwrap();
        project.source_spec.page_count += 1;
        page
    }
}

fn read<T: DeserializeOwned>(dir: &Path, file: &str) -> T {
    serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
}

fn candidate(outcome: IngestOutcome) -> ValidatedCandidate {
    let IngestOutcome::CandidateReady(candidate) = outcome else {
        panic!("expected candidate, got {outcome:?}");
    };
    candidate
}

#[test]
fn multi_job_attempt_ids_are_scoped_during_recovery() {
    let ex = Exchange::new();
    let mut project = ex.project();
    let mut accepted_page = ex.second_page(&mut project);
    accepted_page.rendered_rev = Some(2);
    accepted_page.review_rev = Some(2);
    let mut other_job = ex.job.clone();
    other_job.render_job_id = "other-job".into();
    other_job.page_id = accepted_page.page_id.clone();
    other_job.attempt_budget = 1;
    project.pages.push(accepted_page);

    let mut pending = ex.first.clone();
    pending.transition(JobState::Pending).unwrap();
    let other_attempt = RenderAttempt::begin(
        &other_job,
        pending.attempt_id.clone(),
        1,
        pending.capabilities.clone(),
        &[],
    )
    .unwrap();
    let mut failed = other_attempt.clone();
    failed.transition(JobState::Failed).unwrap();
    let jobs = [ex.job.clone(), other_job.clone()];
    let mut histories = vec![pending.clone(), failed];
    let plan = reconcile_recovery(&project, &jobs, &histories).unwrap();
    assert_eq!(
        plan.accepted_pages,
        std::slice::from_ref(&other_job.page_id)
    );
    assert_eq!(plan.unaccepted_pages, std::slice::from_ref(&ex.job.page_id));
    assert_eq!(
        plan.reconcile_attempt_ids,
        std::slice::from_ref(&pending.attempt_id)
    );
    assert_eq!(
        plan.reconcile_attempts,
        [AttemptRef {
            render_job_id: ex.job.render_job_id.clone(),
            attempt_id: pending.attempt_id.clone(),
        }]
    );
    assert!(plan.ready_job_ids.is_empty() && plan.blocked_job_ids.is_empty());

    project.pages[1].review_rev = None;
    let plan = reconcile_recovery(&project, &jobs, &histories).unwrap();
    assert_eq!(
        plan.blocked_job_ids,
        std::slice::from_ref(&other_job.render_job_id)
    );

    let mut other_pending = other_attempt;
    other_pending.transition(JobState::Pending).unwrap();
    histories[1] = other_pending;
    let plan = reconcile_recovery(&project, &jobs, &histories).unwrap();
    assert_eq!(plan.reconcile_attempts.len(), 2);
    assert_eq!(
        plan.reconcile_attempts[0].attempt_id,
        plan.reconcile_attempts[1].attempt_id
    );
    assert_eq!(
        plan.reconcile_attempts[1].render_job_id,
        other_job.render_job_id
    );
    histories.push(pending);
    assert!(matches!(
        reconcile_recovery(&project, &jobs, &histories),
        Err(ColorizerError::DuplicateKey(_))
    ));
}

#[test]
fn begin_rejects_a_job_after_its_palette_revision_changes() {
    let ex = Exchange::new().with_second_page();
    let project = ex.project();
    ex.close(ResultOutcome::Failed);
    let prior_history = ex.history();
    for (mask, palette, style, scene) in [
        (
            ex.job.mask_rev,
            ex.job.palette_rev + 1,
            ex.job.style_rev,
            ex.job.scene_rev,
        ),
        (
            ex.job.mask_rev + 1,
            ex.job.palette_rev,
            ex.job.style_rev,
            ex.job.scene_rev,
        ),
        (
            ex.job.mask_rev,
            ex.job.palette_rev,
            ex.job.style_rev + 1,
            ex.job.scene_rev,
        ),
        (
            ex.job.mask_rev,
            ex.job.palette_rev,
            ex.job.style_rev,
            ex.job.scene_rev + 1,
        ),
    ] {
        let mut stale = ex.project();
        stale.pages[0].mask_rev = Some(mask);
        stale.color_bible_rev = Some(palette);
        stale.style_lock_rev = Some(style);
        stale.scene_context_rev = Some(scene);
        commit_project(&ex.root, &stale).unwrap();
        assert!(matches!(
            ex.begin(),
            Err(ColorizerError::StaleRevision { .. })
        ));
        assert_eq!(ex.history(), prior_history);
    }
    let mut unrelated = project;
    unrelated.revision = ex.project().revision;
    unrelated.pages[1].mask_rev = Some(ex.job.mask_rev + 2);
    commit_project(&ex.root, &unrelated).unwrap();
    assert_eq!(ex.begin().unwrap().attempt_id, "attempt-0002");
}

#[test]
fn ingest_quarantines_a_result_after_its_mask_revision_changes() {
    let ex = Exchange::new();
    let mut partial = ex.result.clone();
    partial.outcome = ResultOutcome::Partial;
    let earlier = candidate(ex.ingest(&partial));
    let mut project = ex.project();
    project.pages[0].mask_rev = Some(ex.job.mask_rev + 1);
    commit_project(&ex.root, &project).unwrap();
    let outcome = ex.ingest(&ex.result);
    assert!(
        matches!(outcome, IngestOutcome::Quarantined { reasons } if reasons[0].contains("mask revision"))
    );
    assert!(!ex.active_path().exists());
    assert_eq!(ex.eligible(), None);
    assert_eq!(ex.history()[0].state, JobState::Quarantined);
    assert_eq!(ex.attempt_receipt(&ex.first.attempt_id), earlier);
    assert!(
        ex.root
            .resolve(&earlier.artifact.relpath)
            .unwrap()
            .is_file()
    );
}

#[test]
fn retry_replaces_a_failed_or_cancelled_unaccepted_candidate() {
    for outcome in [ResultOutcome::Failed, ResultOutcome::Cancelled] {
        let ex = Exchange::new();
        let first = candidate(ex.ingest(&ex.result));
        assert_eq!(ex.eligible(), Some(first.clone()));
        ex.close(outcome);
        assert!(!ex.active_path().exists());
        assert_eq!(ex.eligible(), None);
        assert_eq!(ex.attempt_receipt(&ex.first.attempt_id), first);
        // Simulate a closed predecessor pointer from an older version.
        fs::write(ex.active_path(), serde_json::to_vec(&first).unwrap()).unwrap();
        assert_eq!(ex.eligible(), None);
        assert!(ex.root.resolve(&first.artifact.relpath).unwrap().is_file());

        let mut retry = ex.result.clone();
        retry.attempt_id = ex.begin().unwrap().attempt_id;
        retry.artifacts[0].sha256 = None;
        image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
            .save(ex.root.resolve(&retry.artifacts[0].relpath).unwrap())
            .unwrap();
        let second = candidate(ex.ingest(&retry));
        assert_ne!(first.sha256, second.sha256);
        assert_eq!(candidate(ex.ingest(&retry)), second);
        assert_eq!(ex.attempt_receipt(&retry.attempt_id), second);
        assert!(matches!(
            ex.ingest(&ex.result),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(
            serde_json::from_slice::<ValidatedCandidate>(&fs::read(ex.active_path()).unwrap())
                .unwrap(),
            second
        );
        assert_eq!(ex.history().len(), 2);
    }
}

#[test]
fn partial_candidate_has_a_persistent_binding() {
    let ex = Exchange::new();
    let mut partial = ex.result.clone();
    partial.outcome = ResultOutcome::Partial;
    let receipt = candidate(ex.ingest(&partial));
    assert_eq!(ex.eligible(), None);
    assert_eq!(
        serde_json::from_slice::<ValidatedCandidate>(&fs::read(ex.active_path()).unwrap()).unwrap(),
        receipt
    );
    assert_eq!(ex.attempt_receipt(&partial.attempt_id), receipt);
    assert_eq!(ex.history()[0].state, JobState::ArtifactReceived);
    assert_eq!(candidate(ex.ingest(&ex.result)), receipt);
    assert_eq!(ex.history()[0].state, JobState::Validated);
    assert_eq!(ex.eligible(), Some(receipt));
}

fn with_broken_reference(ex: &Exchange, mut check: impl FnMut()) {
    let path = ex.root.resolve(&ex.job.references[0].relpath).unwrap();
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, b"changed reference").unwrap();
    check();
    fs::remove_file(&path).unwrap();
    check();
    fs::create_dir(&path).unwrap();
    check();
    fs::remove_dir(&path).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn changed_reference_cannot_consume_an_attempt() {
    let ex = Exchange::new().with_reference();
    ex.close(ResultOutcome::Failed);
    let before = ex.history();
    with_broken_reference(&ex, || {
        assert!(
            ex.begin().is_err(),
            "changed, missing, or unreadable reference was accepted"
        );
        assert_eq!(ex.history(), before);
    });
    assert_eq!(ex.begin().unwrap().attempt_id, "attempt-0002");
}

#[test]
fn changed_reference_cannot_be_ingested_or_verify_a_previous_original() {
    let ex = Exchange::new().with_reference();
    let before = ex.history();
    with_broken_reference(&ex, || {
        assert!(matches!(
            ex.ingest(&ex.result),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(ex.history(), before);
        assert!(!ex.active_path().exists());
    });
    let accepted = candidate(ex.ingest(&ex.result));
    let before = ex.history();
    let receipt = fs::read(ex.active_path()).unwrap();
    with_broken_reference(&ex, || {
        assert!(matches!(
            ex.ingest(&ex.result),
            IngestOutcome::Quarantined { .. }
        ));
        assert!(load_eligible_candidate(&ex.root, &ex.job.render_job_id).is_err());
        assert!(verify_render_ingestion(&ex.root, &ex.project(), &ex.job).is_err());
        assert_eq!(ex.history(), before);
        assert_eq!(fs::read(ex.active_path()).unwrap(), receipt);
    });
    assert_eq!(candidate(ex.ingest(&ex.result)), accepted);
    assert_eq!(
        verify_render_ingestion(&ex.root, &ex.project(), &ex.job).unwrap(),
        accepted
    );
}

// A directory at the expected file path is unreadable as a PNG on both platforms.
fn with_broken_canonical(ex: &Exchange, mut check: impl FnMut()) {
    let project = ex.project();
    let page = &project.pages[0];
    let path = ex.root.resolve(&page.canonical_relpath).unwrap();
    let original = ex.root.resolve(&page.original_relpath).unwrap();
    let bytes = fs::read(&path).unwrap();

    fs::write(&path, b"replaced canonical PNG").unwrap();
    check();
    fs::remove_file(&path).unwrap();
    check();
    fs::create_dir(&path).unwrap();
    check();
    fs::remove_dir(&path).unwrap();
    fs::write(&path, bytes).unwrap();
    assert_eq!(
        Sha256Digest::from_file(original).unwrap(),
        page.original_sha256
    );
}

#[test]
fn begin_checks_canonical_bytes_before_reserving_an_attempt() {
    let ex = Exchange::new();
    ex.close(ResultOutcome::Failed);
    let before = ex.history();
    with_broken_canonical(&ex, || {
        let error = ex.begin().unwrap_err();
        assert!(error.to_string().contains("canonical source integrity"));
        assert_eq!(ex.history(), before);
    });
    assert_eq!(ex.begin().unwrap().attempt_id, "attempt-0002");
    assert_eq!(ex.history().len(), 2);
}

#[test]
fn ingest_checks_canonical_bytes_without_replacing_candidate_or_receipts() {
    let ex = Exchange::new();
    let before = ex.history();
    with_broken_canonical(&ex, || {
        let IngestOutcome::Quarantined { reasons } = ex.ingest(&ex.result) else {
            panic!("invalid canonical source must quarantine the result");
        };
        assert!(reasons.join(" ").contains("canonical source integrity"));
        assert_eq!(ex.history(), before);
        assert!(!ex.active_path().exists());
    });
    let original = candidate(ex.ingest(&ex.result));
    let mut project = ex.project();
    let page = &mut project.pages[0];
    page.layer_rev = Some(2);
    page.rendered_rev = Some(2);
    page.review_rev = Some(2);
    commit_project(&ex.root, &project).unwrap();
    let active_bytes = fs::read(ex.active_path()).unwrap();
    let receipt_path = ex.root.path().join(format!(
        "jobs/{}.{}.candidate.json",
        ex.job.render_job_id, original.attempt_id
    ));
    let receipt_bytes = fs::read(&receipt_path).unwrap();
    let artifact = ex.root.resolve(&original.artifact.relpath).unwrap();
    let artifact_bytes = fs::read(&artifact).unwrap();
    let before = ex.history();
    with_broken_canonical(&ex, || {
        assert!(matches!(
            ex.ingest(&ex.result),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(fs::read(ex.active_path()).unwrap(), active_bytes);
        assert_eq!(fs::read(&receipt_path).unwrap(), receipt_bytes);
        assert_eq!(fs::read(&artifact).unwrap(), artifact_bytes);
        assert_eq!(ex.history(), before);
    });
    assert_eq!(candidate(ex.ingest(&ex.result)), original);
    assert_eq!(ex.history(), before);
}

#[test]
fn later_host_intents_do_not_invalidate_a_reviewed_original() {
    for same_page in [true, false] {
        let ex = if same_page {
            Exchange::new()
        } else {
            Exchange::new().with_second_page()
        };
        let original = candidate(ex.ingest(&ex.result));
        let mut project = ex.project();
        let mut tool_b = ex.first.capabilities.clone();
        tool_b.tool_identity = "tool B".into();
        tool_b.native_mask = CapabilitySupport::Supported;
        let target = &project.pages[if same_page { 0 } else { 1 }].page_id;
        let later_job = prepare_jobs(
            &project,
            &ex.root,
            &tool_b,
            &read(ex.temp.path(), "palette.json"),
            &read(ex.temp.path(), "style.json"),
            ex.job.mode,
        )
        .unwrap()
        .into_iter()
        .find(|job| &job.page_id == target)
        .unwrap();
        assert_ne!(later_job.render_job_id, ex.job.render_job_id);

        // On the same page the other tool must already be in flight when
        // the original receives approval. Other pages can still start later.
        let start = || begin_attempt(&ex.root, &later_job.render_job_id, &tool_b);
        if same_page {
            start().unwrap();
        }
        let rev = project.revision + 1;
        let page = &mut project.pages[0];
        page.layer_rev = Some(rev);
        page.rendered_rev = Some(rev);
        page.review_rev = Some(rev);
        let project = commit_project(&ex.root, &project).unwrap();
        if same_page {
            assert!(
                matches!(start(), Err(ColorizerError::Conflict(reason)) if reason.contains("current review"))
            );
        } else {
            start().unwrap();
        }
        assert_eq!(
            read::<HostCapabilities>(ex.root.path(), "host-capabilities.json"),
            tool_b
        );
        let _lock = ex.root.lock().unwrap();
        assert_eq!(
            verify_render_ingestion(&ex.root, &project, &ex.job).unwrap(),
            original,
            "same page: {same_page}"
        );
    }
}

#[test]
fn successful_ingestion_requires_valid_attempt_capabilities() {
    let ex = Exchange::new();
    let original = candidate(ex.ingest(&ex.result));
    let project = ex.project();
    let _lock = ex.root.lock().unwrap();
    assert_eq!(
        verify_render_ingestion(&ex.root, &project, &ex.job).unwrap(),
        original
    );
    let path = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let mut history = ex.history();
    let caps = &ex.first.capabilities;
    for invalid in [
        HostCapabilities {
            schema_version: SCHEMA_VERSION + 1,
            ..caps.clone()
        },
        HostCapabilities {
            original_retrieval: CapabilitySupport::Unsupported,
            ..caps.clone()
        },
        HostCapabilities {
            original_retrieval: CapabilitySupport::Unknown,
            ..caps.clone()
        },
        HostCapabilities {
            tool_identity: " ".into(),
            ..caps.clone()
        },
        HostCapabilities {
            schema_evidence: " ".into(),
            ..caps.clone()
        },
        HostCapabilities {
            observed_utc: "2026-11-28T00:00:00".into(),
            ..caps.clone()
        },
        HostCapabilities {
            native_mask: CapabilitySupport::Supported,
            ..caps.clone()
        },
    ] {
        history[0].capabilities = invalid;
        fs::write(&path, serde_json::to_vec(&history).unwrap()).unwrap();
        assert!(
            verify_render_ingestion(&ex.root, &project, &ex.job).is_err(),
            "accepted invalid snapshot: {:?}",
            history[0].capabilities
        );
    }
}

#[test]
fn reviewed_layer_keeps_candidate_when_a_failure_arrives() {
    let ex = Exchange::new();
    let original = candidate(ex.ingest(&ex.result));
    let mut project = ex.project();
    let page = &mut project.pages[0];
    page.layer_rev = Some(2);
    page.rendered_rev = Some(2);
    page.review_rev = Some(2);
    commit_project(&ex.root, &project).unwrap();

    let mut failure = ex.result.clone();
    failure.outcome = ResultOutcome::Failed;
    failure.artifacts.clear();
    assert!(matches!(
        ex.ingest(&failure),
        IngestOutcome::Quarantined { .. }
    ));
    assert_eq!(ex.eligible(), Some(original));
    assert_eq!(ex.history()[0].state, JobState::Validated);
}

#[test]
fn prepares_quantized_target_for_the_exact_source_crop() {
    let ex = Exchange::new();
    let mut project = ex.project();
    let page = &mut project.pages[0];
    page.width = 1536;
    page.height = 1024;
    let source = ex.root.resolve(&page.canonical_relpath).unwrap();
    image::GrayImage::from_pixel(1536, 1024, image::Luma([240]))
        .save(&source)
        .unwrap();
    page.canonical_sha256 = Sha256Digest::from_file(source).unwrap();
    let jobs = prepare_jobs_with_target_size(
        &project,
        &ex.root,
        &ex.first.capabilities,
        &read(ex.temp.path(), "palette.json"),
        &read(ex.temp.path(), "style.json"),
        ColorMode::SmoothField,
        Some((1264, 848)),
    )
    .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].crop_rect, [0, 0, 1536, 1024]);
    assert_eq!(jobs[0].transform.kind, TransformKind::UniformScalePad);
    let t = &jobs[0].transform;
    assert_eq!((t.src_width, t.src_height), (1536, 1024));
    assert_eq!((t.dst_width, t.dst_height), (1264, 848));
    assert_eq!((t.pad_left, t.pad_top), (0, 0));
    assert_eq!((t.scale_x, t.scale_y), (1264.0 / 1536.0, 848.0 / 1024.0));
    jobs[0].validate().unwrap();
}

#[test]
fn scaled_original_requires_valid_crop_transform_and_binds_it_on_replay() {
    let ex = Exchange::new();
    let mut result = ex.result.clone();
    let artifact = &mut result.artifacts[0];
    let source = ex.root.resolve(&artifact.relpath).unwrap();
    image::RgbImage::from_pixel(12, 8, image::Rgb([70, 120, 180]))
        .save(&source)
        .unwrap();
    artifact.sha256 = Some(Sha256Digest::from_file(source).unwrap());
    artifact.width = Some(12);
    artifact.height = Some(8);
    let transform = CoordinateTransform::uniform_scale_pad(4, 4, 12, 8).unwrap();
    assert_eq!((transform.pad_left, transform.pad_top), (2, 0));

    for (declared, expected) in [
        (None, "image dimensions"),
        (
            Some(CoordinateTransform {
                scale_x: 3.0,
                pad_left: 0,
                ..transform.clone()
            }),
            "coordinate transform",
        ),
        (
            Some(CoordinateTransform::uniform_scale_pad(6, 4, 12, 8).unwrap()),
            "source crop",
        ),
    ] {
        result.declared_transform = declared;
        assert!(matches!(
            ex.ingest(&result),
            IngestOutcome::Quarantined { reasons } if reasons[0].contains(expected)
        ));
        assert_eq!(ex.eligible(), None);
    }

    result.declared_transform = Some(transform.clone());
    let receipt = candidate(ex.ingest(&result));
    assert_eq!(receipt.declared_transform, Some(transform.clone()));
    assert_eq!(ex.attempt_receipt(&ex.first.attempt_id), receipt);
    assert_eq!(candidate(ex.ingest(&result)), receipt);

    result.declared_transform = Some(CoordinateTransform {
        pad_left: 1,
        ..transform
    });
    assert!(matches!(
        ex.ingest(&result),
        IngestOutcome::Quarantined { reasons } if reasons[0].contains("conflicts")
    ));
    assert_eq!(ex.eligible(), Some(receipt.clone()));
    let project = ex.project();
    let _lock = ex.root.lock().unwrap();
    assert_eq!(
        verify_render_ingestion(&ex.root, &project, &ex.job).unwrap(),
        receipt
    );
}
