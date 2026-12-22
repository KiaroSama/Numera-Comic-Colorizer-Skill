use colorizer_ir::*;

#[test]
fn terminal_attempts_cannot_be_reopened() {
    for state in [JobState::Accepted, JobState::Failed, JobState::Cancelled] {
        assert!(state.validate_transition(JobState::Submitted).is_err());
    }
    assert!(
        JobState::Prepared
            .validate_transition(JobState::Submitted)
            .is_err()
    );
    assert!(
        JobState::AwaitingHostRender
            .validate_transition(JobState::ArtifactReceived)
            .is_ok()
    );
    assert!(
        JobState::OutcomeUnknown
            .validate_transition(JobState::Prepared)
            .is_err()
    );
}

#[test]
fn singleton_shard_does_not_schedule_empty_work() {
    let plan = BatchPlan::for_pages(1, None).unwrap();
    assert_eq!(plan.shards.len(), 1);
    assert!(plan.diagnostic.is_some());
    assert_eq!(BatchPlan::book_parallelism(8, 12), 4);
}

#[test]
fn attempt_budget_blocks_unresolved_or_exhausted_jobs() {
    assert!(reserve_attempt(3, 3, None).is_err());
    assert!(reserve_attempt(1, 3, Some(JobState::OutcomeUnknown)).is_err());
    assert_eq!(reserve_attempt(1, 3, Some(JobState::Failed)).unwrap(), 2);
}

#[test]
fn reg_ir_one_pixel_scaled_transform_accepts_f32_rounding() {
    let transform = CoordinateTransform::uniform_scale_pad(25, 25, 1, 1).unwrap();
    assert!(transform.validate().is_ok());
    let mut too_small = transform;
    too_small.scale_x = 0.03;
    too_small.scale_y = 0.03;
    assert!(too_small.validate().is_err());
}

#[test]
fn stale_worker_generation_and_review_writer_are_rejected() {
    let project = Project::new(
        "book",
        SourceSpec {
            kind: SourceKind::Folder,
            original_name: "book".into(),
            page_count: 0,
            chapter_metadata: None,
        },
        "1",
    )
    .unwrap();
    let mut row = AssignmentReceipt {
        project_id: project.project_id.clone(),
        project_revision: project.revision,
        worker_id: "reviewer".into(),
        generation: 2,
        role: StageRole::Stage5aAdversarialReviewer,
        canonical_writer: false,
        read_only: true,
        nested: false,
        approves_own_work: false,
        page_ids: vec![],
        dependencies: [("source".into(), Sha256Digest::from_bytes(b"source"))]
            .into_iter()
            .collect(),
    };
    assert!(validate_assignments(&project, std::slice::from_ref(&row), 2, "coordinator").is_ok());
    assert!(matches!(
        validate_assignments(&project, std::slice::from_ref(&row), 3, "coordinator"),
        Err(ColorizerError::StaleRevision { .. })
    ));
    row.canonical_writer = true;
    assert!(validate_assignment(&project, &row).is_err());
}

#[test]
fn outcome_unknown_is_reconciled_by_same_attempt_only() {
    let req: RenderJobRequest = serde_json::from_value(serde_json::json!({
        "schema_version":1,"render_job_id":"job", "page_id":"p0", "crop_rect":[0,0,1,1],
        "source_sha256":Sha256Digest::from_bytes(b"source"),"source_dims":[1,1],
        "transform":{"kind":"identity","src_width":1,"src_height":1,"dst_width":1,"dst_height":1,"pad_left":0,"pad_top":0,"scale_x":1,"scale_y":1},
        "mode":"region_flat", "mask_rev":1,"palette_rev":1,"style_rev":1,"scene_rev":1,
        "expected_role":"color_proposal","prompt_text":"Color proposal."
    })).unwrap();
    let caps = HostCapabilities {
        schema_version: SCHEMA_VERSION,
        tool_identity: "fixture".into(),
        model_identity: None,
        observed_utc: "2026-11-28T00:00:00Z".into(),
        schema_evidence: "local".into(),
        source_edit: CapabilitySupport::Supported,
        max_references: None,
        native_mask: CapabilitySupport::Unknown,
        output_size_control: CapabilitySupport::Supported,
        original_retrieval: CapabilitySupport::Supported,
        seed_control: CapabilitySupport::Unsupported,
        async_jobs: CapabilitySupport::Unknown,
    };
    let mut attempt = RenderAttempt::begin(&req, "first".into(), 1, caps.clone(), &[]).unwrap();
    assert_eq!(attempt.events[0].kind, AttemptEventKind::SubmissionIntent);
    attempt.transition(JobState::OutcomeUnknown).unwrap();
    assert!(
        RenderAttempt::begin(
            &req,
            "second".into(),
            1,
            caps,
            std::slice::from_ref(&attempt)
        )
        .is_err()
    );
    let mut result = RenderJobResult {
        schema_version: 1,
        render_job_id: "job".into(),
        attempt_id: "second".into(),
        outcome: ResultOutcome::Pending,
        artifacts: vec![],
        reported_tool: None,
        reported_model: None,
        declared_transform: None,
        warnings: vec![],
    };
    assert!(result.validate_binding(&req, &attempt).is_err());
    result.attempt_id = "first".into();
    assert_eq!(
        result.validate_binding(&req, &attempt).unwrap(),
        JobState::Pending
    );
    let mut rewritten = req;
    rewritten.cast_approval_sha256 = Some(Sha256Digest::from_bytes(b"new cast packet"));
    assert!(result.validate_binding(&rewritten, &attempt).is_err());
}
