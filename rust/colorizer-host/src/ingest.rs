use crate::{
    jobs::{history_path, read_history, read_request},
    store::*,
};
use colorizer_ir::*;
use image::{GenericImageView, ImageReader, Limits};
use std::io::Cursor;

pub fn ingest_result(root: &WorkRoot, result: &RenderJobResult) -> ColorizerResult<IngestOutcome> {
    let _lock = root.lock()?;
    if result.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(result.schema_version));
    }
    let job = read_request(root, &result.render_job_id)?;
    let mut history = read_history(root, &job)?;
    let Some(attempt) = history
        .last_mut()
        .filter(|a| a.attempt_id == result.attempt_id)
    else {
        return Ok(quarantine("result does not match the active attempt"));
    };
    if matches!(attempt.state, JobState::Cancelled | JobState::Failed) {
        return if matches!(
            (attempt.state, result.outcome),
            (JobState::Cancelled, ResultOutcome::Cancelled)
                | (JobState::Failed, ResultOutcome::Failed)
        ) {
            Ok(IngestOutcome::StateUpdated)
        } else {
            Ok(quarantine("attempt is closed"))
        };
    }
    let next = match result.outcome {
        ResultOutcome::Submitted => Some(JobState::Submitted),
        ResultOutcome::Pending => Some(JobState::Pending),
        ResultOutcome::Failed => Some(JobState::Failed),
        ResultOutcome::Cancelled => Some(JobState::Cancelled),
        ResultOutcome::OutcomeUnknown => Some(JobState::OutcomeUnknown),
        ResultOutcome::Succeeded | ResultOutcome::Partial => None,
    };
    if let Some(next) = next {
        if !result.artifacts.is_empty() {
            return Ok(quarantine("status message cannot carry image artifacts"));
        }
        if attempt.state != next {
            result.validate_binding(&job, attempt)?;
            attempt.transition(next)?;
            write_json(&history_path(root, &job.render_job_id)?, &history, true)?;
        }
        return Ok(IngestOutcome::StateUpdated);
    }
    if !matches!(
        attempt.state,
        JobState::AwaitingHostRender
            | JobState::Submitted
            | JobState::Pending
            | JobState::OutcomeUnknown
            | JobState::ArtifactReceived
            | JobState::Validated
            | JobState::Composed
            | JobState::ReviewRequired
            | JobState::Accepted
    ) {
        return Ok(quarantine("attempt cannot receive an artifact"));
    }
    let Some(primary) = result
        .artifacts
        .iter()
        .find(|a| a.role == job.expected_role)
    else {
        return Ok(quarantine("original of expected role is missing"));
    };
    let mut verified = None;
    for artifact in &result.artifacts {
        match verify_artifact(root, artifact, &job) {
            Ok(value) => {
                if std::ptr::eq(primary, artifact) {
                    verified = Some(value);
                }
            }
            Err(error) => return Ok(quarantine(&error.to_string())),
        }
    }
    let Some((mut artifact, digest, bytes)) = verified else {
        return Ok(quarantine("original of expected role is missing"));
    };
    let receipt_path = path(root, format!("jobs/{}.candidate.json", job.render_job_id))?;
    let prior: Option<ValidatedCandidate> = optional_json(&receipt_path)?;
    if let Some(prior) = &prior {
        if prior.render_job_id != job.render_job_id
            || prior.attempt_id != attempt.attempt_id
            || prior.sha256 != digest
        {
            return Ok(quarantine(
                "candidate conflicts with the accepted artifact; prepare a new job revision",
            ));
        }
        if Sha256Digest::from_file(root.resolve(&prior.artifact.relpath)?)? != digest {
            return Err(ColorizerError::DigestMismatch("stored candidate".into()));
        }
    } else if matches!(
        attempt.state,
        JobState::Validated | JobState::Composed | JobState::ReviewRequired | JobState::Accepted
    ) {
        return Err(ColorizerError::MissingArtifact(
            "validated candidate receipt".into(),
        ));
    }
    let candidate = if let Some(prior) = prior {
        prior
    } else {
        let ext = artifact
            .format
            .as_deref()
            .ok_or_else(|| ColorizerError::Validation("missing decoded image format".into()))?;
        artifact.relpath = RelativeWorkPath::new(format!("candidates/{digest}.{ext}"))?;
        write_bytes(&root.resolve(&artifact.relpath)?, &bytes, false)?;
        ValidatedCandidate {
            render_job_id: job.render_job_id.clone(),
            attempt_id: attempt.attempt_id.clone(),
            artifact,
            sha256: digest,
        }
    };
    if attempt
        .state
        .validate_transition(JobState::ArtifactReceived)
        .is_ok()
    {
        attempt.transition(JobState::ArtifactReceived)?;
    }
    if result.outcome == ResultOutcome::Succeeded && attempt.state == JobState::ArtifactReceived {
        write_json(&receipt_path, &candidate, false)?;
        attempt.transition(JobState::Validated)?;
    }
    write_json(&history_path(root, &job.render_job_id)?, &history, true)?;
    Ok(IngestOutcome::CandidateReady(candidate))
}
fn quarantine(reason: &str) -> IngestOutcome {
    IngestOutcome::Quarantined {
        reasons: vec![reason.into()],
    }
}
fn verify_artifact(
    root: &WorkRoot,
    artifact: &ResultArtifact,
    job: &RenderJobRequest,
) -> ColorizerResult<(ResultArtifact, Sha256Digest, Vec<u8>)> {
    if !artifact.is_original {
        return Err(ColorizerError::Validation(
            "preview and thumbnail artifacts are not allowed".into(),
        ));
    }
    let bytes = read_bounded(&root.resolve(&artifact.relpath)?, 128 * 1024 * 1024)?;
    let mut reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let format = reader
        .format()
        .ok_or_else(|| ColorizerError::UnsupportedInput("unrecognized image format".into()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    let mut metadata = ImageReader::with_format(Cursor::new(&bytes), format);
    metadata.limits(limits.clone());
    let (w, h) = metadata.into_dimensions().map_err(image_error)?;
    if u64::from(w) * u64::from(h) > 32 * 1024 * 1024 {
        return Err(ColorizerError::Validation(
            "image pixel limit exceeded".into(),
        ));
    }
    if artifact.role != ArtifactRole::PaletteSheet
        && (w, h) != (job.transform.dst_width, job.transform.dst_height)
    {
        return Err(ColorizerError::Validation(
            "image dimensions do not match the declared transform".into(),
        ));
    }
    reader.limits(limits);
    let image = reader.decode().map_err(image_error)?;
    if image.dimensions() != (w, h)
        || artifact.role == ArtifactRole::ColorLayer && !image.color().has_alpha()
    {
        return Err(ColorizerError::Validation(
            "invalid image geometry or missing color layer alpha".into(),
        ));
    }
    let digest = Sha256Digest::from_bytes(&bytes);
    if artifact
        .sha256
        .as_ref()
        .is_some_and(|claim| claim != &digest)
    {
        return Err(ColorizerError::DigestMismatch("original image".into()));
    }
    if artifact.width.is_some_and(|claim| claim != w)
        || artifact.height.is_some_and(|claim| claim != h)
    {
        return Err(ColorizerError::Validation(
            "original image dimensions do not match the declared metadata".into(),
        ));
    }
    let mut artifact = artifact.clone();
    artifact.sha256 = Some(digest.clone());
    artifact.width = Some(w);
    artifact.height = Some(h);
    artifact.format = format.extensions_str().first().map(|s| (*s).into());
    Ok((artifact, digest, bytes))
}
fn image_error(error: image::ImageError) -> ColorizerError {
    ColorizerError::Validation(format!("invalid original image: {error}"))
}
