use super::*;

fn prompt_path(ex: &Exchange) -> std::path::PathBuf {
    ex.root
        .path()
        .join(format!("jobs/{}.prompt.json", ex.job.render_job_id))
}

#[test]
fn reg_attempt_history_rejects_a_corrupted_closed_attempt() {
    let ex = Exchange::new();
    ex.close(ResultOutcome::Failed);
    let path = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let valid = ex.history();
    for field in ["attempt", "job", "event", "state"] {
        let mut bad = valid.clone();
        match field {
            "attempt" => bad[0].attempt_id = "attempt-0002".into(),
            "job" => bad[0].render_job_id = "other".into(),
            "event" => bad[0].events[1].kind = AttemptEventKind::SubmissionIntent,
            "state" => bad[0].state = JobState::Cancelled,
            _ => unreachable!(),
        }
        let bytes = serde_json::to_vec(&bad).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
        assert!(ex.begin().is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, serde_json::to_vec(&valid).unwrap()).unwrap();
    assert_eq!(ex.begin().unwrap().attempt_id, "attempt-0002");
    assert_eq!(
        colorizer_host::jobs::read_validated_history(&ex.root, &ex.job)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn reg_successful_candidate_requires_previous_attempts_to_be_closed() {
    let ex = Exchange::new();
    ex.close(ResultOutcome::Failed);
    let second = ex.begin().unwrap();
    let mut result = ex.result.clone();
    result.attempt_id = second.attempt_id;
    let original = candidate(ex.ingest(&result));
    let project = ex.project();
    let path = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let valid = fs::read(&path).unwrap();
    let mut history = ex.history();
    history[0].state = JobState::Pending;
    history[0].events.last_mut().unwrap().state = JobState::Pending;
    fs::write(&path, serde_json::to_vec(&history).unwrap()).unwrap();

    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    assert!(load_eligible_candidate(&ex.root, &ex.job.render_job_id).is_err());
    assert!(verify_render_ingestion(&ex.root, &project, &ex.job).is_err());

    fs::write(path, valid).unwrap();
    assert_eq!(ex.eligible(), Some(original.clone()));
    assert_eq!(
        verify_render_ingestion(&ex.root, &project, &ex.job).unwrap(),
        original
    );
}

#[test]
fn reg_orphan_attempt_blocks_reusing_active_and_archived_receipts() {
    let ex = Exchange::new();
    candidate(ex.ingest(&ex.result));
    let path = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let saved = fs::read(&path).unwrap();
    let active = fs::read(ex.active_path()).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    assert!(ex.begin().is_err());
    assert_eq!(fs::read(ex.active_path()).unwrap(), active);
    assert!(!path.exists());
    fs::write(&path, saved).unwrap();
    ex.close(ResultOutcome::Failed);
    let truncated = fs::read(&path).unwrap();
    let second = ex.begin().unwrap();
    let mut result = ex.result.clone();
    result.attempt_id.clone_from(&second.attempt_id);
    candidate(ex.ingest(&result));
    fs::remove_file(ex.active_path()).unwrap();
    let archive = ex.attempt_receipt(&second.attempt_id);
    fs::write(&path, &truncated).unwrap();
    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    assert!(ex.begin().is_err());
    assert_eq!(fs::read(&path).unwrap(), truncated);
    assert_eq!(ex.attempt_receipt(&second.attempt_id), archive);
    let archive_path = ex.root.path().join(format!(
        "jobs/{}.{}.candidate.json",
        ex.job.render_job_id, second.attempt_id
    ));
    fs::write(&archive_path, b"{").unwrap();
    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    assert!(ex.begin().is_err());
    assert_eq!(fs::read(&archive_path).unwrap(), b"{");
    assert_eq!(fs::read(&path).unwrap(), truncated);
}

#[test]
fn reg_orphan_attempt_keeps_known_archive_corruption_local() {
    let ex = Exchange::new();
    let original = candidate(ex.ingest(&ex.result));
    let archive = ex.root.path().join(format!(
        "jobs/{}.{}.candidate.json",
        ex.job.render_job_id, ex.first.attempt_id
    ));
    let saved = fs::read(&archive).unwrap();
    let history = ex.history();
    fs::write(&archive, b"{").unwrap();
    assert_eq!(
        colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).unwrap(),
        history
    );
    assert!(ex.begin().is_err());
    assert!(verify_render_ingestion(&ex.root, &ex.project(), &ex.job).is_err());
    assert_eq!(ex.history(), history);
    assert_eq!(fs::read(&archive).unwrap(), b"{");

    let active = fs::read(ex.active_path()).unwrap();
    fs::write(ex.active_path(), b"{").unwrap();
    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    fs::write(ex.active_path(), active).unwrap();
    fs::write(&archive, &saved).unwrap();
    assert_eq!(ex.eligible(), Some(original));
    ex.close(ResultOutcome::Failed);

    // A malformed archive must not become a ready job when all attempts are closed.
    let closed = ex.history();
    fs::write(&archive, b"{").unwrap();
    assert!(colorizer_host::jobs::read_validated_history(&ex.root, &ex.job).is_err());
    assert!(ex.begin().is_err());
    assert_eq!(ex.history(), closed);
    assert_eq!(fs::read(&archive).unwrap(), b"{");
}

#[test]
fn a_lost_prompt_does_not_prevent_closing_a_pending_attempt() {
    for (outcome, expected) in [
        (ResultOutcome::Cancelled, JobState::Cancelled),
        (ResultOutcome::Failed, JobState::Failed),
    ] {
        let ex = Exchange::new();
        let mut status = RenderJobResult {
            outcome: ResultOutcome::Pending,
            artifacts: vec![],
            ..ex.result.clone()
        };
        assert_eq!(ex.ingest(&status), IngestOutcome::StateUpdated);
        let pending = ex.history();
        assert_eq!(pending[0].state, JobState::Pending);
        let prompt = prompt_path(&ex);
        let saved = fs::read(&prompt).unwrap();
        fs::remove_file(&prompt).unwrap();

        status.outcome = outcome;
        status.attempt_id = "attempt-0002".into();
        assert!(matches!(
            ex.ingest(&status),
            IngestOutcome::Quarantined { .. }
        ));
        status.attempt_id.clone_from(&ex.first.attempt_id);
        status.artifacts.clone_from(&ex.result.artifacts);
        assert!(matches!(
            ex.ingest(&status),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(ex.history(), pending);

        ex.close(outcome);
        let closed = ex.history();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].state, expected);
        assert_eq!(closed[0].events.len(), pending[0].events.len() + 1);
        ex.close(outcome);
        assert!(ex.begin().is_err());
        assert_eq!(ex.history(), closed);
        fs::write(prompt, saved).unwrap();
        assert_eq!(ex.begin().unwrap().attempt_id, "attempt-0002");
    }
}

#[test]
fn cancellation_still_requires_a_valid_intent_when_the_prompt_is_missing() {
    let ex = Exchange::new();
    let path = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let mut pending = ex.first.clone();
    pending.transition(JobState::Pending).unwrap();
    fs::remove_file(prompt_path(&ex)).unwrap();
    let cancellation = RenderJobResult {
        outcome: ResultOutcome::Cancelled,
        artifacts: vec![],
        ..ex.result.clone()
    };
    let mut bad_event = pending.clone();
    bad_event.events[1].kind = AttemptEventKind::SubmissionIntent;
    let mut bad_caps = pending.clone();
    bad_caps.capabilities.tool_identity.clear();
    for invalid in [bad_event, bad_caps] {
        let bytes = serde_json::to_vec(&[invalid]).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            ex.ingest(&cancellation),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(path, serde_json::to_vec(&[pending]).unwrap()).unwrap();
    ex.close(ResultOutcome::Cancelled);
    assert_eq!(ex.history()[0].state, JobState::Cancelled);
}

#[test]
fn a_missing_prompt_cannot_keep_a_stale_partial_candidate_active() {
    let ex = Exchange::new();
    let partial = RenderJobResult {
        outcome: ResultOutcome::Partial,
        ..ex.result.clone()
    };
    let original = candidate(ex.ingest(&partial));
    fs::remove_file(prompt_path(&ex)).unwrap();
    let mut project = ex.project();
    project.pages[0].mask_rev = Some(ex.job.mask_rev + 1);
    commit_project(&ex.root, &project).unwrap();
    assert!(matches!(
        ex.ingest(&ex.result),
        IngestOutcome::Quarantined { .. }
    ));
    assert_eq!(ex.history()[0].state, JobState::Quarantined);
    assert!(!ex.active_path().exists());
    assert_eq!(ex.attempt_receipt(&ex.first.attempt_id), original);
}

#[test]
fn a_prompt_is_required_to_ingest_images_or_verify_an_archived_original() {
    let ex = Exchange::new();
    let prompt = prompt_path(&ex);
    let saved = fs::read(&prompt).unwrap();
    fs::remove_file(&prompt).unwrap();
    let before = ex.history();
    for outcome in [ResultOutcome::Partial, ResultOutcome::Succeeded] {
        let result = RenderJobResult {
            outcome,
            ..ex.result.clone()
        };
        assert!(matches!(
            ex.ingest(&result),
            IngestOutcome::Quarantined { .. }
        ));
        assert_eq!(ex.history(), before);
        assert!(!ex.active_path().exists());
    }
    fs::write(&prompt, &saved).unwrap();
    let original = candidate(ex.ingest(&ex.result));
    let project = ex.project();
    let _lock = ex.root.lock().unwrap();
    fs::remove_file(&prompt).unwrap();
    assert!(load_eligible_candidate(&ex.root, &ex.job.render_job_id).is_err());
    fs::remove_file(ex.active_path()).unwrap();
    assert!(verify_render_ingestion(&ex.root, &project, &ex.job).is_err());
    fs::write(prompt, saved).unwrap();
    assert_eq!(
        verify_render_ingestion(&ex.root, &project, &ex.job).unwrap(),
        original
    );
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
        assert!(load_eligible_candidate(&ex.root, &ex.job.render_job_id).is_err());
        assert!(
            verify_render_ingestion(&ex.root, &project, &ex.job).is_err(),
            "accepted invalid snapshot: {:?}",
            history[0].capabilities
        );
    }
    history[0].capabilities = caps.clone();
    let good = serde_json::to_vec(&history).unwrap();
    history[0].events[0].state = JobState::Validated;
    fs::write(&path, serde_json::to_vec(&history).unwrap()).unwrap();
    assert!(load_eligible_candidate(&ex.root, &ex.job.render_job_id).is_err());
    assert_eq!(
        fs::read(&path).unwrap(),
        serde_json::to_vec(&history).unwrap()
    );
    fs::write(&path, good).unwrap();
    assert_eq!(ex.eligible(), Some(original));
}

#[test]
fn corrupt_intent_cannot_publish_the_first_candidate() {
    let ex = Exchange::new();
    let id = &ex.job.render_job_id;
    let history = ex.root.path().join(format!("jobs/{id}.attempts.json"));
    let archived = ex
        .root
        .path()
        .join(format!("jobs/{id}.{}.candidate.json", ex.first.attempt_id));
    let original = fs::read(&history).unwrap();
    let mut mismatched = ex.first.clone();
    mismatched.events[0].state = JobState::Validated;
    let bad = serde_json::to_vec(&[mismatched]).unwrap();
    fs::write(&history, &bad).unwrap();
    assert!(matches!(
        ingest_result(&ex.root, &ex.result),
        Err(ColorizerError::Conflict(_))
    ));
    assert_eq!(fs::read(&history).unwrap(), bad);
    assert!(!archived.exists() && !ex.active_path().exists());

    for case in ["retrieval", "intent", "route", "event"] {
        let mut attempt = ex.first.clone();
        match case {
            "retrieval" => attempt.capabilities.original_retrieval = CapabilitySupport::Unsupported,
            "intent" => {
                attempt.transition(JobState::Pending).unwrap();
                attempt.events[0].state = JobState::Validated;
            }
            "route" => attempt.capabilities.native_mask = CapabilitySupport::Supported,
            "event" => {
                attempt.transition(JobState::Pending).unwrap();
                attempt.events[1].kind = AttemptEventKind::SubmissionIntent;
            }
            _ => unreachable!(),
        }
        let bad = serde_json::to_vec(&[attempt]).unwrap();
        fs::write(&history, &bad).unwrap();
        assert!(
            matches!(ex.ingest(&ex.result), IngestOutcome::Quarantined { .. }),
            "{case}"
        );
        assert_eq!(fs::read(&history).unwrap(), bad);
        assert!(!archived.exists() && !ex.active_path().exists());
    }
    fs::write(history, original).unwrap();
    let accepted = candidate(ex.ingest(&ex.result));
    assert_eq!(ex.eligible(), Some(accepted));
    assert_eq!(ex.history().len(), 1);
}

#[test]
fn a_partial_receipt_must_match_the_complete_source_before_promotion() {
    let ex = Exchange::new();
    let mut partial = ex.result.clone();
    partial.outcome = ResultOutcome::Partial;
    let receipt = candidate(ex.ingest(&partial));
    let history = ex.history();
    let archive = ex.root.path().join(format!(
        "jobs/{}.{}.candidate.json",
        ex.job.render_job_id, ex.first.attempt_id
    ));
    let active = ex.active_path();
    let archived = fs::read(&archive).unwrap();
    let original = fs::read(&active).unwrap();
    for case in ["width", "role", "format", "flag", "path"] {
        let mut altered = receipt.clone();
        match case {
            "width" => altered.artifact.width = Some(42),
            "role" => altered.artifact.role = ArtifactRole::PaletteSheet,
            "format" => altered.artifact.format = Some("webp".into()),
            "flag" => altered.artifact.is_original = false,
            "path" => altered.artifact.relpath = ex.result.artifacts[0].relpath.clone(),
            _ => unreachable!(),
        }
        assert_ne!(receipt, altered);
        let changed = serde_json::to_vec(&altered).unwrap();
        fs::write(&active, &changed).unwrap();
        fs::write(&archive, &changed).unwrap();
        assert!(
            matches!(ex.ingest(&ex.result), IngestOutcome::Quarantined { .. }),
            "{case}"
        );
        assert_eq!(ex.history(), history);
        assert_eq!(fs::read(&active).unwrap(), changed);
        assert_eq!(fs::read(&archive).unwrap(), changed);
    }
    fs::write(&active, original).unwrap();
    fs::write(&archive, archived).unwrap();
    assert_eq!(candidate(ex.ingest(&ex.result)), receipt);
    assert_eq!(ex.eligible(), Some(receipt));
}
