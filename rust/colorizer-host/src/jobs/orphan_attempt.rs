use super::*;
use std::fs;

pub(super) fn check_receipts(
    root: &WorkRoot,
    job: &RenderJobRequest,
    history: &[RenderAttempt],
    for_reservation: bool,
) -> ColorizerResult<()> {
    let defer_known_archive_errors = !for_reservation
        && history
            .last()
            .is_some_and(|attempt| !attempt.state.is_closed_unaccepted());
    let prefix = format!("{}.", job.render_job_id);
    for entry in fs::read_dir(path(root, "jobs")?)? {
        let name = entry?.file_name();
        let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(&prefix)) else {
            continue;
        };
        if suffix != "candidate.json"
            && !(suffix.starts_with("attempt-") && suffix.ends_with(".candidate.json"))
        {
            continue;
        }
        let file = path(root, format!("jobs/{prefix}{suffix}"))?;
        let receipt: ValidatedCandidate = match read_json(&file) {
            Ok(receipt) => receipt,
            // An archive named for an already recorded attempt cannot authorize a retry.
            // Candidate and page review verification will report its unreadable contents.
            Err(_)
                if defer_known_archive_errors
                    && history.iter().any(|attempt| {
                        suffix == format!("{}.candidate.json", attempt.attempt_id)
                    }) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        let attempt_id = PageId::new(receipt.attempt_id.as_str())?;
        let identity_matches = suffix == "candidate.json"
            || suffix == format!("{}.candidate.json", receipt.attempt_id);
        if !identity_matches
            || receipt.render_job_id != job.render_job_id
            || !history
                .iter()
                .any(|attempt| attempt.attempt_id == receipt.attempt_id)
        {
            return Err(ColorizerError::Conflict(format!(
                "render job {} has an unexplained candidate receipt; reconcile attempt {}",
                job.render_job_id, attempt_id
            )));
        }
    }
    Ok(())
}
