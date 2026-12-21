use super::*;

#[test]
fn reg_result_transition_matches_partial_success_and_replay() {
    let mut ex = Exchange::new();
    let history = ex
        .root
        .path()
        .join(format!("jobs/{}.attempts.json", ex.job.render_job_id));
    ex.result.outcome = ResultOutcome::Partial;
    let attempt: Vec<RenderAttempt> = load(
        history.parent().unwrap(),
        history.file_name().unwrap().to_str().unwrap(),
    );
    assert_eq!(
        ex.result.validate_binding(&ex.job, &attempt[0]).unwrap(),
        JobState::ArtifactReceived
    );
    assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
    assert_eq!(ex.state(), JobState::ArtifactReceived);
    ex.result.outcome = ResultOutcome::Succeeded;
    for _ in 0..2 {
        let attempts: Vec<RenderAttempt> = load(
            history.parent().unwrap(),
            history.file_name().unwrap().to_str().unwrap(),
        );
        assert_eq!(
            ex.result.validate_binding(&ex.job, &attempts[0]).unwrap(),
            JobState::Validated
        );
        assert!(matches!(ex.ingest(), IngestOutcome::CandidateReady(_)));
        assert_eq!(ex.state(), JobState::Validated);
    }
    ex.result.outcome = ResultOutcome::Cancelled;
    ex.result.artifacts.clear();
    let attempts: Vec<RenderAttempt> = load(
        history.parent().unwrap(),
        history.file_name().unwrap().to_str().unwrap(),
    );
    assert_eq!(
        ex.result.validate_binding(&ex.job, &attempts[0]).unwrap(),
        JobState::Cancelled
    );
    assert_eq!(ex.ingest(), IngestOutcome::StateUpdated);
    assert_eq!(ex.state(), JobState::Cancelled);
}
