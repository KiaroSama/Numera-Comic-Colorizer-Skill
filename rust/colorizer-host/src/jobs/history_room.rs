use super::*;

pub(crate) fn history_bytes_with_room(history: &[RenderAttempt]) -> ColorizerResult<Vec<u8>> {
    let bytes = json_bytes(&history)?;
    let mut closing = history.to_vec();
    if let Some(attempt) = closing.last_mut() {
        let states: &[JobState] = match attempt.state {
            JobState::AwaitingHostRender
            | JobState::Submitted
            | JobState::Pending
            | JobState::OutcomeUnknown => &[
                JobState::ArtifactReceived,
                JobState::Validated,
                JobState::Quarantined,
            ],
            JobState::ArtifactReceived => &[JobState::Validated, JobState::Quarantined],
            JobState::Validated => &[JobState::Quarantined],
            _ => &[],
        };
        for &state in states {
            attempt.state = state;
            attempt.events.push(AttemptEvent {
                kind: AttemptEventKind::Transition,
                // Maximum fractional precision emitted by document::now().
                recorded_utc: "2000-01-01T00:00:00.123456789Z".into(),
                state,
            });
        }
    }
    json_bytes(&closing)?;
    Ok(bytes)
}

#[test]
fn reg_history_room_exact_reservation_and_one_byte_short() {
    let temp = tempfile::tempdir().unwrap();
    crate::generate_exchange_examples(temp.path()).unwrap();
    let mut attempt: RenderAttempt = read_json(&temp.path().join("attempt.json")).unwrap();
    let mut longest = attempt.clone();
    for state in [
        JobState::ArtifactReceived,
        JobState::Validated,
        JobState::Quarantined,
    ] {
        longest.transition(state).unwrap();
        longest.events.last_mut().unwrap().recorded_utc = "2000-01-01T00:00:00.123456789Z".into();
    }
    let available = (16 << 20) - json_bytes(&[longest]).unwrap().len();
    attempt
        .capabilities
        .schema_evidence
        .push_str(&"x".repeat(available));
    assert!(history_bytes_with_room(std::slice::from_ref(&attempt)).is_ok());
    attempt.capabilities.schema_evidence.push('x');
    assert!(matches!(
        history_bytes_with_room(&[attempt]),
        Err(ColorizerError::BudgetExhausted(_))
    ));
}
