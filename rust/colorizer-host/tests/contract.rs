use colorizer_host::*;
use colorizer_ir::*;

#[test]
fn offline_fixture_ingests_original_and_quarantines_changes() {
    let temp = tempfile::tempdir().unwrap();
    generate_exchange_examples(temp.path()).unwrap();
    let root = WorkRoot::open(temp.path()).unwrap();
    let read = |name| std::fs::read(temp.path().join(name)).unwrap();
    let request: RenderJobRequest = serde_json::from_slice(&read("request.json")).unwrap();
    let attempt: RenderAttempt = serde_json::from_slice(&read("attempt.json")).unwrap();
    let mut result: RenderJobResult = serde_json::from_slice(&read("result.json")).unwrap();
    let unknown: RenderJobResult = serde_json::from_slice(&read("outcome_unknown.json")).unwrap();
    assert_eq!(attempt.events[0].kind, AttemptEventKind::SubmissionIntent);
    assert!(begin_attempt(&root, &request.render_job_id, &attempt.capabilities).is_err());
    assert!(matches!(
        ingest_result(&root, &unknown).unwrap(),
        IngestOutcome::StateUpdated
    ));
    result.artifacts[0].is_original = false;
    assert!(matches!(
        ingest_result(&root, &result).unwrap(),
        IngestOutcome::Quarantined { .. }
    ));
    result.artifacts[0].is_original = true;
    result.artifacts[0].sha256 = None;
    for _ in 0..2 {
        let IngestOutcome::CandidateReady(candidate) = ingest_result(&root, &result).unwrap()
        else {
            panic!("candidate expected")
        };
        assert_eq!(candidate.artifact.width, Some(4));
        assert_eq!(
            candidate.sha256,
            Sha256Digest::from_file(root.resolve(&candidate.artifact.relpath).unwrap()).unwrap()
        );
    }
    let path = root.resolve(&result.artifacts[0].relpath).unwrap();
    image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
        .save(path)
        .unwrap();
    assert!(matches!(
        ingest_result(&root, &result).unwrap(),
        IngestOutcome::Quarantined { .. }
    ));
}

struct Exchange {
    temp: tempfile::TempDir,
    root: WorkRoot,
    job: RenderJobRequest,
    result: RenderJobResult,
    caps: HostCapabilities,
}
impl Exchange {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        generate_exchange_examples(temp.path()).unwrap();
        let root = WorkRoot::open(temp.path()).unwrap();
        let attempt: RenderAttempt = load(temp.path(), "attempt.json");
        let job = load(temp.path(), "request.json");
        let result = load(temp.path(), "result.json");
        Self {
            temp,
            root,
            job,
            result,
            caps: attempt.capabilities,
        }
    }
    fn ingest(&self) -> IngestOutcome {
        ingest_result(&self.root, &self.result).unwrap()
    }
    fn state(&self) -> JobState {
        let history: Vec<RenderAttempt> = load(
            self.root.path(),
            &format!("jobs/{}.attempts.json", self.job.render_job_id),
        );
        history.last().unwrap().state
    }
    fn replace_request(&self) {
        let file = self
            .root
            .path()
            .join(format!("jobs/{}.json", self.job.render_job_id));
        std::fs::write(file, serde_json::to_vec(&self.job).unwrap()).unwrap();
    }
    fn status(&self, outcome: ResultOutcome) {
        let mut result = self.result.clone();
        result.outcome = outcome;
        result.artifacts.clear();
        assert!(matches!(
            ingest_result(&self.root, &result).unwrap(),
            IngestOutcome::StateUpdated
        ));
    }
}
fn load<T: serde::de::DeserializeOwned>(dir: &std::path::Path, name: &str) -> T {
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}
#[test]
fn invalid_capability_observations_do_not_spend_a_retry_or_replace_the_snapshot() {
    let ex = Exchange::new();
    ex.status(ResultOutcome::Failed);
    let history = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let snapshot = ex.root.path().join("host-capabilities.json");
    let before = (
        std::fs::read(&history).unwrap(),
        std::fs::read(&snapshot).unwrap(),
    );
    for (field, bad) in [
        ("tool_identity", "  "),
        ("model_identity", ""),
        ("schema_evidence", " "),
        ("observed_utc", "invalidZ"),
        ("observed_utc", "2026-02-30T12:00:00Z"),
        ("observed_utc", "2026-12-05T09:21:00+00:00"),
    ] {
        let mut value = serde_json::to_value(&ex.caps).unwrap();
        value[field] = bad.into();
        let caps: HostCapabilities = serde_json::from_value(value).unwrap();
        assert!(
            select_capability_route(&caps, ex.job.mode, 0).is_err(),
            "{field}"
        );
        assert!(
            begin_attempt(&ex.root, &ex.job.render_job_id, &caps).is_err(),
            "{field}"
        );
        assert_eq!(
            (
                std::fs::read(&history).unwrap(),
                std::fs::read(&snapshot).unwrap()
            ),
            before
        );
    }
    let mut valid = ex.caps.clone();
    valid.observed_utc = "2026-12-05T09:21:00.123Z".into();
    assert_eq!(
        begin_attempt(&ex.root, &ex.job.render_job_id, &valid)
            .unwrap()
            .attempt_id,
        "attempt-0002"
    );
}

#[test]
fn routes_do_not_assume_support_or_drop_references() {
    let mut ex = Exchange::new();
    let route = |caps: &HostCapabilities, count| {
        select_capability_route(caps, ColorMode::SmoothField, count).unwrap()
    };
    ex.caps.max_references = Some(1);
    assert_eq!(
        route(&ex.caps, 1),
        RouteSelection::SourceConditionedLocalMask
    );
    assert_eq!(route(&ex.caps, 2), RouteSelection::AwaitingHostRender);
    ex.caps.max_references = Some(2);
    ex.caps.native_mask = CapabilitySupport::Unsupported;
    assert_eq!(
        route(&ex.caps, 2),
        RouteSelection::SourceConditionedLocalMask
    );
    ex.caps.native_mask = CapabilitySupport::Supported;
    assert_eq!(route(&ex.caps, 2), RouteSelection::SourceEditNativeMask);
    ex.caps.source_edit = CapabilitySupport::Unsupported;
    let selected = route(&ex.caps, 2);
    assert_eq!(selected, RouteSelection::PaletteOnlyFallback);
    assert!(
        build_prompt_pack(&ex.job, selected)
            .unwrap()
            .prompt
            .contains("No source image is supplied.")
    );
    ex.caps.source_edit = CapabilitySupport::Unknown;
    assert_eq!(route(&ex.caps, 0), RouteSelection::AwaitingHostRender);
}

#[test]
fn source_edit_prompt_requires_color_only_changes() {
    let ex = Exchange::new();
    let pack = build_prompt_pack(&ex.job, RouteSelection::SourceConditionedLocalMask).unwrap();
    for forbidden in [
        "Changing image dimensions or aspect ratio",
        "Altering source textures, screentones, hatching, or object shapes",
    ] {
        assert!(pack.forbidden_changes.iter().any(|item| item == forbidden));
        assert!(pack.prompt.contains(forbidden));
    }
    assert!(pack.prompt.contains(
        "Preserve exact source dimensions, aspect ratio, geometry, ink, textures, screentones, and object shapes; apply color only."
    ));
}

#[test]
fn attempts_stay_closed_and_budget_counts_deliberate_retries() {
    let mut ex = Exchange::new();
    ex.status(ResultOutcome::Submitted);
    ex.status(ResultOutcome::Pending);
    ex.status(ResultOutcome::Cancelled);
    assert!(matches!(ex.ingest(), IngestOutcome::Quarantined { .. }));
    for i in 2..=3 {
        let attempt = begin_attempt(&ex.root, &ex.job.render_job_id, &ex.caps).unwrap();
        assert_eq!(attempt.attempt_id, format!("attempt-{i:04}"));
        ex.result.attempt_id = attempt.attempt_id;
        ex.status(ResultOutcome::Failed);
    }
    assert!(matches!(
        begin_attempt(&ex.root, &ex.job.render_job_id, &ex.caps),
        Err(ColorizerError::BudgetExhausted(_))
    ));
}
#[test]
fn validates_attempt_geometry_format_and_partial_state() {
    let mut ex = Exchange::new();
    ex.result.attempt_id = "attempt-9999".into();
    assert!(matches!(ex.ingest(), IngestOutcome::Quarantined { .. }));
    ex.result.attempt_id = "attempt-0001".into();
    let name = RelativeWorkPath::new("candidates/opaque.jpg").unwrap();
    let disk = ex.root.resolve(&name).unwrap();
    let artifact = &mut ex.result.artifacts[0];
    artifact.relpath = name;
    artifact.sha256 = None;
    artifact.width = Some(5);
    image::RgbImage::from_pixel(5, 4, image::Rgb([20, 30, 40]))
        .save(&disk)
        .unwrap();
    assert!(matches!(ex.ingest(), IngestOutcome::Quarantined { .. }));
    ex.job.transform.kind = TransformKind::UniformScalePad;
    ex.job.transform.dst_width = 5;
    ex.replace_request();
    ex.result.outcome = ResultOutcome::Partial;
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(ex.state(), JobState::ArtifactReceived);
    ex.result.outcome = ResultOutcome::Succeeded;
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(ex.state(), JobState::Validated);
}
#[test]
fn rejects_mismatched_claims_and_fills_omitted_image_metadata() {
    let mut ex = Exchange::new();
    let artifact = &ex.result.artifacts[0];
    let file = ex.root.resolve(&artifact.relpath).unwrap();
    let digest = Sha256Digest::from_file(file).unwrap();
    let original = artifact.clone();

    for (field, artifact) in [
        (
            "sha256",
            ResultArtifact {
                sha256: Some(Sha256Digest::from_bytes(b"different image")),
                ..original.clone()
            },
        ),
        (
            "width",
            ResultArtifact {
                width: Some(5),
                ..original.clone()
            },
        ),
        (
            "height",
            ResultArtifact {
                height: Some(5),
                ..original.clone()
            },
        ),
    ] {
        ex.result.artifacts[0] = artifact;
        assert!(
            matches!(ex.ingest(), IngestOutcome::Quarantined { .. }),
            "mismatched {field} must quarantine the result"
        );
        assert_eq!(ex.state(), JobState::AwaitingHostRender);
    }

    ex.result.artifacts[0] = ResultArtifact {
        sha256: None,
        width: None,
        height: None,
        ..original
    };
    let IngestOutcome::CandidateReady(candidate) = ex.ingest() else {
        panic!("candidate expected when metadata is omitted");
    };
    assert_eq!(candidate.artifact.sha256, Some(digest));
    assert_eq!(
        (candidate.artifact.width, candidate.artifact.height),
        (Some(4), Some(4))
    );
}

#[test]
fn rejects_remote_paths_corrupt_images_and_opaque_layers() {
    let mut ex = Exchange::new();
    for name in [
        "https://example.com/original.png",
        "/tmp/file.png",
        "../file.png",
        "C:/file.png",
        r"\\host\file.png",
    ] {
        let mut value = serde_json::to_value(&ex.result).unwrap();
        value["artifacts"][0]["relpath"] = name.into();
        assert!(
            serde_json::from_value::<RenderJobResult>(value).is_err(),
            "{name}"
        );
    }
    ex.job.expected_role = ArtifactRole::ColorLayer;
    ex.result.artifacts[0].role = ArtifactRole::ColorLayer;
    ex.replace_request();
    assert!(matches!(ex.ingest(), IngestOutcome::Quarantined { .. }));
    let disk = ex.root.resolve(&ex.result.artifacts[0].relpath).unwrap();
    let bytes = std::fs::read(&disk).unwrap();
    std::fs::write(disk, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(ex.ingest(), IngestOutcome::Quarantined { .. }));
}
#[test]
fn fixture_hashes_match_real_bytes() {
    if let Some(dir) = std::env::var_os("COLORIZER_GENERATE_EXCHANGE_EXAMPLES") {
        generate_exchange_examples(std::path::Path::new(&dir)).unwrap();
    }
    let ex = Exchange::new();
    let inputs: serde_json::Value = load(ex.temp.path(), "inputs.json");
    for input in inputs["files"].as_array().unwrap() {
        let file = ex.temp.path().join(input["relpath"].as_str().unwrap());
        assert_eq!(
            input["sha256"].as_str().unwrap(),
            Sha256Digest::from_file(file).unwrap().as_str()
        );
    }
    assert_eq!(
        ex.result.artifacts[0].sha256.as_ref().unwrap(),
        &Sha256Digest::from_file(ex.root.resolve(&ex.result.artifacts[0].relpath).unwrap())
            .unwrap()
    );
    assert!(
        load::<RenderJobResult>(ex.temp.path(), "outcome_unknown.json")
            .artifacts
            .is_empty()
    );
}

#[test]
fn checked_in_example_is_a_complete_exchange() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/host-exchange");
    let inputs: serde_json::Value = load(&dir, "inputs.json");
    for input in inputs["files"].as_array().unwrap() {
        let file = dir.join(input["relpath"].as_str().unwrap());
        assert_eq!(
            input["sha256"].as_str().unwrap(),
            Sha256Digest::from_file(file).unwrap().as_str(),
        );
    }
    let root = WorkRoot::open(&dir).unwrap();
    let job: RenderJobRequest = load(&dir, "request.json");
    let attempt: RenderAttempt = load(&dir, "attempt.json");
    let result: RenderJobResult = load(&dir, "result.json");
    let unknown: RenderJobResult = load(&dir, "outcome_unknown.json");
    job.validate().unwrap();
    let saved_job: RenderJobRequest =
        load(root.path(), &format!("jobs/{}.json", job.render_job_id));
    assert_eq!(job, saved_job);
    assert_eq!(
        result.validate_binding(&job, &attempt).unwrap(),
        JobState::Validated
    );
    assert_eq!(
        unknown.validate_binding(&job, &attempt).unwrap(),
        JobState::OutcomeUnknown
    );
    assert_eq!(
        job.source_sha256,
        Sha256Digest::from_file(root.path().join("source/page.png")).unwrap()
    );
    for a in &result.artifacts {
        assert_eq!(
            a.sha256.as_ref().unwrap(),
            &Sha256Digest::from_file(root.resolve(&a.relpath).unwrap()).unwrap()
        );
    }
}
#[test]
fn rejects_unknown_job_and_out_of_bounds_crop() {
    let mut ex = Exchange::new();
    let id = ex.result.render_job_id.clone();
    ex.result.render_job_id = "another-page-job".into();
    assert!(ingest_result(&ex.root, &ex.result).is_err());
    ex.result.render_job_id = id;
    ex.job.crop_rect[0] = 1;
    ex.replace_request();
    assert!(ingest_result(&ex.root, &ex.result).is_err());
    assert_eq!(ex.state(), JobState::AwaitingHostRender);
}
#[test]
fn omitted_primary_preserves_historical_managed_request_digest() {
    let mut job: RenderJobRequest =
        serde_json::from_str(include_str!("../../../examples/host-exchange/request.json")).unwrap();
    job.cast_approval_sha256 = Some(Sha256Digest::from_bytes(b"synthetic prior cast approval"));
    job.region_mappings = serde_json::from_value(serde_json::json!([{
        "region_id":"face-1","character_id":null,"state_id":null,
        "swatch_key":"base","srgb":[200,160,140]
    }]))
    .unwrap();
    job.validate().unwrap();
    assert_eq!(
        job.managed_request_digest().unwrap().unwrap().as_str(),
        "7a99f7e379ad37612cebe8e7593df1b01cbe15f7222d5a558949879c8dea3196"
    );
}

#[test]
fn repair_prompt_only_names_the_failed_region_and_evidence() {
    let mut ex = Exchange::new();
    let region = RegionId::new("face-1").unwrap();
    ex.job.region_mappings = ["face-1", "shirt-2"]
        .into_iter()
        .map(|id| RegionColorMapping {
            target: None,
            materials: vec![],
            selected_material_ref_id: None,
            region_id: RegionId::new(id).unwrap(),
            character_id: None,
            state_id: None,
            swatch_key: "base".into(),
            srgb: [200, 160, 140],
        })
        .collect();
    ex.job.region_mappings[1].target = Some(RegionTarget {
        label: 2,
        bounds: [0, 0, 4, 4],
        interior: [1, 1],
        labels_relpath: RelativeWorkPath::new("masks/labels.png").unwrap(),
        labels_sha256: Sha256Digest::from_bytes(b"labels"),
    });
    let evidence = Sha256Digest::from_bytes(b"review evidence");
    let prompt = build_repair_prompt(
        &ex.job,
        RouteSelection::SourceConditionedLocalMask,
        &region,
        &evidence,
    )
    .unwrap();
    assert!(prompt.prompt.contains(region.as_str()));
    assert!(prompt.prompt.contains(evidence.as_str()));
    assert!(!prompt.prompt.contains("shirt-2"));
    assert!(!prompt.prompt.contains("target.label"));
    let spatial = build_repair_prompt(
        &ex.job,
        RouteSelection::SourceConditionedLocalMask,
        &ex.job.region_mappings[1].region_id,
        &evidence,
    )
    .unwrap();
    assert!(spatial.prompt.contains("target.label"));
    assert!(!spatial.prompt.contains("face-1"));
    assert!(
        build_prompt_pack(&ex.job, RouteSelection::SourceEditNativeMask)
            .unwrap()
            .prompt
            .contains("target.label")
    );
    assert!(
        build_repair_prompt(
            &ex.job,
            RouteSelection::PaletteOnlyFallback,
            &region,
            &evidence
        )
        .is_err()
    );
}

#[test]
fn oversized_next_receipt_preserves_snapshot_and_attempt_history() {
    let mut ex = Exchange::new();
    ex.status(ResultOutcome::Failed);
    ex.caps.schema_evidence = "e".repeat(9 << 20);
    let id = &ex.job.render_job_id;
    let second = begin_attempt(&ex.root, id, &ex.caps).unwrap();
    let mut closed = ex.result.clone();
    closed.attempt_id = second.attempt_id;
    closed.outcome = ResultOutcome::Failed;
    closed.artifacts.clear();
    ingest_result(&ex.root, &closed).unwrap();
    let snapshot = ex.root.path().join("host-capabilities.json");
    let history = ex.root.path().join(format!("jobs/{id}.attempts.json"));
    let prior = [
        Sha256Digest::from_file(&snapshot).unwrap(),
        Sha256Digest::from_file(&history).unwrap(),
    ];
    ex.caps.tool_identity = "second observation".into();
    assert!(matches!(
        begin_attempt(&ex.root, id, &ex.caps),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    assert_eq!(
        [
            Sha256Digest::from_file(snapshot).unwrap(),
            Sha256Digest::from_file(history).unwrap()
        ],
        prior
    );
}

#[test]
fn multi_image_originals_are_quarantined_without_consuming_the_attempt() {
    let mut ex = Exchange::new();
    let dir = ex.root.path().join("candidates");
    let initial = ex.result.artifacts[0].clone();
    for (name, bytes) in [
        (
            "motion.png",
            include_bytes!("../../../tests/fixtures/rasters/animated.png").as_slice(),
        ),
        (
            "motion.webp",
            include_bytes!("../../../tests/fixtures/rasters/animated.webp").as_slice(),
        ),
        (
            "pages.tiff",
            include_bytes!("../../../tests/fixtures/rasters/pages.tiff").as_slice(),
        ),
    ] {
        let digest = Sha256Digest::from_bytes(bytes);
        std::fs::write(dir.join(name), bytes).unwrap();
        ex.result.artifacts[0] = ResultArtifact {
            relpath: RelativeWorkPath::new(format!("candidates/{name}")).unwrap(),
            format: None,
            sha256: Some(digest),
            ..initial.clone()
        };
        let IngestOutcome::Quarantined { reasons } = ex.ingest() else {
            panic!("accepted multiple frames in {name}");
        };
        assert!(
            reasons
                .iter()
                .any(|r| r.contains("animated or multi-image")),
            "{name}: {reasons:?}"
        );
        assert_eq!(ex.state(), JobState::AwaitingHostRender);
        assert!(
            load_eligible_candidate(&ex.root, &ex.job.render_job_id)
                .unwrap()
                .is_none()
        );
    }
    ex.result.artifacts[0] = initial;
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
}

#[test]
fn eligibility_rechecks_stored_pixels_and_rejects_disagreeing_receipts() {
    let ex = Exchange::new();
    let IngestOutcome::CandidateReady(candidate) = ex.ingest() else {
        panic!("missing original");
    };
    let path = ex.root.resolve(&candidate.artifact.relpath).unwrap();
    let original = std::fs::read(&path).unwrap();
    let load = || load_eligible_candidate(&ex.root, &ex.job.render_job_id);
    image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
        .save(&path)
        .unwrap();
    assert!(load().is_err());
    std::fs::write(&path, &original).unwrap();
    let receipt = ex.root.path().join(format!(
        "jobs/{}.{}.candidate.json",
        ex.job.render_job_id, candidate.attempt_id
    ));
    let saved = std::fs::read(&receipt).unwrap();
    let mut changed = candidate.clone();
    changed.artifact.width = Some(5);
    std::fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(load().is_err());
    std::fs::write(&receipt, b"{").unwrap();
    assert!(load().is_err());
    std::fs::write(&receipt, saved).unwrap();
    assert_eq!(load().unwrap(), Some(candidate.clone()));
    assert!(matches!(
        load_eligible_image_with_budget(&ex.root, &ex.job.render_job_id, Some(1)),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    let (verified, image) =
        load_eligible_image_with_budget(&ex.root, &ex.job.render_job_id, Some(1 << 20))
            .unwrap()
            .unwrap();
    assert_eq!(verified, candidate);
    assert_eq!(image, image::load_from_memory(&original).unwrap());
    assert_eq!(ex.state(), JobState::Validated);
}

#[test]
fn split_scan_host_receipt_binds_the_original_and_the_correct_green() {
    let mut ex = Exchange::new();
    let bytes = include_bytes!("../../../tests/fixtures/rasters/split-green.jpg");
    let artifact = &mut ex.result.artifacts[0];
    artifact.relpath = RelativeWorkPath::new("candidates/green.jpg").unwrap();
    artifact.sha256 = Some(Sha256Digest::from_bytes(bytes));
    artifact.width = Some(16);
    artifact.height = Some(16);
    artifact.format = Some("jpg".into());
    std::fs::write(ex.root.resolve(&artifact.relpath).unwrap(), bytes).unwrap();
    ex.result.declared_transform =
        Some(CoordinateTransform::uniform_scale_pad(4, 4, 16, 16).unwrap());
    let IngestOutcome::CandidateReady(candidate) = ex.ingest() else {
        panic!("expected a verified separate-scan host image");
    };
    let (receipt, pixels) = load_eligible_image(&ex.root, &ex.job.render_job_id)
        .unwrap()
        .unwrap();
    assert_eq!(receipt, candidate);
    assert_eq!(receipt.sha256, Sha256Digest::from_bytes(bytes));
    let rgb = pixels.into_rgb8();
    assert_eq!(rgb.dimensions(), (16, 16));
    assert!(rgb.pixels().all(|p| p[0] <= 2 && p[1] >= 253 && p[2] <= 3));
}

#[test]
fn ordinary_stills_keep_their_format_and_measured_bytes() {
    use image::ImageFormat::{Jpeg, Png, Tiff, WebP};

    for format in [Png, Jpeg, WebP, Tiff] {
        let mut ex = Exchange::new();
        let ext = format.extensions_str()[0];
        let rel = RelativeWorkPath::new(format!("candidates/still.{ext}")).unwrap();
        let file = ex.root.resolve(&rel).unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([100, 178, 221]))
            .save_with_format(&file, format)
            .unwrap();
        let digest = Sha256Digest::from_file(&file).unwrap();
        let artifact = &mut ex.result.artifacts[0];
        artifact.relpath = rel;
        artifact.sha256 = None;
        artifact.format = None;
        let IngestOutcome::CandidateReady(receipt) = ex.ingest() else {
            panic!("expected a single {format:?} frame");
        };
        assert_eq!(receipt.sha256, digest);
        assert_eq!(receipt.artifact.format.as_deref(), Some(ext));
        let (verified, image) = load_eligible_image(&ex.root, &ex.job.render_job_id)
            .unwrap()
            .unwrap();
        assert_eq!(verified, receipt);
        assert_eq!((image.width(), image.height()), (4, 4));
        assert_eq!(image, image::open(&file).unwrap());
    }
}

#[test]
fn two_originals_for_the_same_role_do_not_choose_a_winner_by_array_order() {
    let mut ex = Exchange::new();
    let id = &ex.job.render_job_id;
    let history = ex.root.path().join(format!("jobs/{id}.attempts.json"));
    let saved = std::fs::read(&history).unwrap();
    let attempt: RenderAttempt = load(ex.temp.path(), "attempt.json");
    let mut other = ex.result.artifacts[0].clone();
    other.relpath = RelativeWorkPath::new("candidates/second.png").unwrap();
    other.sha256 = None;
    image::RgbImage::from_pixel(4, 4, image::Rgb([19, 34, 59]))
        .save(ex.root.resolve(&other.relpath).unwrap())
        .unwrap();
    ex.result.artifacts.push(other);
    for _ in 0..2 {
        assert!(ex.result.validate_binding(&ex.job, &attempt).is_err());
        let IngestOutcome::Quarantined { reasons } = ex.ingest() else {
            panic!("accepted two different host originals in the same role");
        };
        assert!(
            reasons
                .iter()
                .any(|reason| reason.contains("multiple originals"))
        );
        assert!(load_eligible_candidate(&ex.root, id).unwrap().is_none());
        assert_eq!(std::fs::read(&history).unwrap(), saved);
        ex.result.artifacts.reverse();
    }
    ex.result.artifacts[1].role = ArtifactRole::PaletteSheet;
    assert!(ex.result.validate_binding(&ex.job, &attempt).is_ok());
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(ex.state(), JobState::Validated);
}

#[path = "support/result_transition.rs"]
mod result_transition;

#[path = "support/history_room.rs"]
mod history_room;
