use super::*;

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
