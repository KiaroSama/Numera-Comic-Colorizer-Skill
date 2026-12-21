use super::*;

#[test]
fn reg_history_room_retries_an_interrupted_pointer_publication() {
    let ex = Exchange::new();
    let id = &ex.job.render_job_id;
    let file = |suffix| ex.root.path().join(format!("jobs/{id}.{suffix}.json"));
    let outcome = ex.ingest();
    assert!(matches!(outcome, IngestOutcome::CandidateReady(_)));
    let active = file("candidate");
    let before = std::fs::read(&active).unwrap();
    let attempts = std::fs::read(file("attempts")).unwrap();
    // Recreate interruption after the durable history write but before the active pointer.
    std::fs::remove_file(&active).unwrap();
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(std::fs::read(active).unwrap(), before);
    assert_eq!(std::fs::read(file("attempts")).unwrap(), attempts);
}

#[test]
fn reg_history_room_repeated_pending_can_still_cancel() {
    let ex = Exchange::new();
    for _ in 0..12 {
        ex.status(ResultOutcome::Pending);
    }
    ex.status(ResultOutcome::Cancelled);
    assert_eq!(ex.state(), JobState::Cancelled);
}

#[test]
fn reg_history_room_rejects_progress_with_no_closing_capacity() {
    let mut ex = Exchange::new();
    let file = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    let mut attempts: Vec<RenderAttempt> =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let current = serde_json::to_vec_pretty(&attempts).unwrap().len() + 1;
    attempts[0]
        .capabilities
        .schema_evidence
        .push_str(&"x".repeat((16 << 20) - current - 100));
    let mut saved = serde_json::to_vec_pretty(&attempts).unwrap();
    saved.push(b'\n');
    std::fs::write(&file, &saved).unwrap();
    let original = ex.result.clone();
    ex.result.outcome = ResultOutcome::Submitted;
    ex.result.artifacts.clear();
    assert!(ingest_result(&ex.root, &ex.result).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    let length = attempts[0].capabilities.schema_evidence.len() - 4096;
    attempts[0].capabilities.schema_evidence.truncate(length);
    std::fs::write(&file, serde_json::to_vec_pretty(&attempts).unwrap()).unwrap();
    ex.result = original;
    ex.result.outcome = ResultOutcome::Partial;
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    ex.result.outcome = ResultOutcome::Succeeded;
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(ex.state(), JobState::Validated);
}
