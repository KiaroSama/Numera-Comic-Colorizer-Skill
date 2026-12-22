use crate::{
    jobs::{
        history_bytes_with_room, history_path, read_history, read_request, stale_job_context,
        validate_attempt_route, validate_history_events, validate_job_inputs,
        validate_job_references,
    },
    store::*,
};
use colorizer_ir::*;
use image::{DynamicImage, GenericImageView, ImageReader, Limits};
use std::{fs, io::Cursor, path::PathBuf};

pub fn ingest_result(root: &WorkRoot, result: &RenderJobResult) -> ColorizerResult<IngestOutcome> {
    let _lock = root.lock()?;
    if result.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(result.schema_version));
    }
    let project = load_project_unlocked(root)?;
    let job = read_request(root, &result.render_job_id)?;
    let mut history = read_history(root, &job)?;
    let Some(last) = history
        .len()
        .checked_sub(1)
        .filter(|&i| history[i].attempt_id == result.attempt_id)
    else {
        return Ok(quarantine("result does not match the active attempt"));
    };
    let attempt = &history[last];
    if let Err(error) = validate_history_events(&job, &history) {
        return Ok(quarantine(&error.to_string()));
    }
    // A pending or partial submission cannot have supplied the approved render.
    let finalized = attempt.state == JobState::Accepted
        || !attempt.state.awaits_host_result()
            && !attempt.state.is_closed_unaccepted()
            && project.pages.iter().any(|p| {
                p.page_id == job.page_id && p.layer_rev.is_some() && p.review_rev.is_some()
            });
    let stale_reason = match validate_job_inputs(root, &project, &job) {
        Ok(()) => stale_job_context(&project, &job).map(|(reason, _)| reason.to_owned()),
        Err(error @ ColorizerError::StaleCastApproval) => Some(error.to_string()),
        Err(error) => return Ok(quarantine(&error.to_string())),
    };
    if let Some(reason) = stale_reason {
        if !finalized && !attempt.state.is_closed_unaccepted() {
            close_attempt(root, &job, &mut history, JobState::Quarantined)?;
        }
        return Ok(quarantine(&reason));
    }
    let active_path = candidate_path(root, &job.render_job_id)?;
    let transform = match effective_transform(&job, result.declared_transform.as_ref()) {
        Ok(transform) => transform,
        Err(error) => return Ok(quarantine(&error.to_string())),
    };
    let next = match result.outcome {
        ResultOutcome::Submitted => Some(JobState::Submitted),
        ResultOutcome::Pending => Some(JobState::Pending),
        ResultOutcome::Failed => Some(JobState::Failed),
        ResultOutcome::Cancelled => Some(JobState::Cancelled),
        ResultOutcome::OutcomeUnknown => Some(JobState::OutcomeUnknown),
        ResultOutcome::Succeeded | ResultOutcome::Partial => None,
    };
    if attempt.state.is_closed_unaccepted() && next != Some(attempt.state) {
        return Ok(quarantine("attempt is closed"));
    }
    if let Some(next) = next {
        if !result.artifacts.is_empty() {
            return Ok(quarantine("status message cannot carry image artifacts"));
        }
        if next.is_closed_unaccepted() {
            if finalized {
                return Ok(quarantine("result cannot close a reviewed candidate"));
            }
            close_attempt(root, &job, &mut history, next)?;
        } else if attempt.state != next {
            result.validate_binding(&job, attempt)?;
            history[last].transition(next)?;
            let receipts = history_bytes_with_room(&history)?;
            write_bytes(&history_path(root, &job.render_job_id)?, &receipts, true)?;
        }
        return Ok(IngestOutcome::StateUpdated);
    }
    // Status receipts can settle the attempt even if the saved prompt is missing.
    if let Err(error) = validate_attempt_route(root, &job, &attempt.capabilities) {
        return Ok(quarantine(&error.to_string()));
    }
    if attempt.state == JobState::Prepared {
        return Ok(quarantine("attempt cannot receive an artifact"));
    }
    let primary = match result.expected_original(job.expected_role) {
        Ok(original) => original,
        Err(error) => return Ok(quarantine(&error.to_string())),
    };
    let next = match result.validate_binding(&job, attempt) {
        Ok(next) => next,
        Err(error) => return Ok(quarantine(&error.to_string())),
    };
    let mut verified = None;
    for artifact in &result.artifacts {
        match verify_artifact(
            root,
            artifact,
            transform,
            result.declared_transform.is_some(),
            None,
        ) {
            Ok(VerifiedArtifact {
                artifact: checked,
                digest,
                bytes,
                ..
            }) => {
                let origin = match crate::guide::origin(root, &checked, &digest, &job, transform) {
                    Ok(proof) => proof,
                    Err(error) => return Ok(quarantine(&error.to_string())),
                };
                if std::ptr::eq(primary, artifact) {
                    verified = Some((checked, digest, bytes, origin));
                }
            }
            Err(error) => return Ok(quarantine(&error.to_string())),
        }
    }
    let Some((mut artifact, digest, bytes, guide_provenance)) = verified else {
        return Ok(quarantine("original of expected role is missing"));
    };
    let attempt_path = attempt_candidate_path(root, &job.render_job_id, &attempt.attempt_id)?;
    let active: Option<ValidatedCandidate> = optional_json(&active_path)?;
    let mut prior: Option<ValidatedCandidate> = optional_json(&attempt_path)?;
    if let Some(active) = &active {
        if active.render_job_id != job.render_job_id {
            return Ok(quarantine("active candidate does not belong to the job"));
        }
        if active.attempt_id == attempt.attempt_id {
            if prior.as_ref().is_some_and(|prior| prior != active) {
                return Ok(quarantine(
                    "active candidate conflicts with its attempt receipt",
                ));
            }
            prior = Some(active.clone());
        } else if finalized
            || !history
                .iter()
                .any(|a| a.attempt_id == active.attempt_id && a.state.is_closed_unaccepted())
        {
            return Ok(quarantine(
                "candidate conflicts with another eligible attempt",
            ));
        }
    }
    let ext = artifact
        .format
        .as_deref()
        .ok_or_else(|| ColorizerError::Validation("missing decoded image format".into()))?;
    artifact.relpath = RelativeWorkPath::new(format!("candidates/{digest}.{ext}"))?;
    let candidate = ValidatedCandidate {
        guide_provenance,
        render_job_id: job.render_job_id.clone(),
        attempt_id: attempt.attempt_id.clone(),
        artifact,
        sha256: digest,
        declared_transform: result.declared_transform.clone(),
    };
    let stored = root.resolve(&candidate.artifact.relpath)?;
    let publish_original = prior.is_none();
    if let Some(prior) = prior {
        if prior != candidate {
            return Ok(quarantine(
                "candidate conflicts with the verified original for this attempt",
            ));
        }
        if Sha256Digest::from_bounded_file(stored, ResultArtifact::MAX_BYTES)? != candidate.sha256 {
            return Err(ColorizerError::DigestMismatch("stored candidate".into()));
        }
    } else if finalized
        || matches!(
            attempt.state,
            JobState::Validated | JobState::Composed | JobState::ReviewRequired
        )
    {
        return Err(ColorizerError::MissingArtifact(
            "validated candidate receipt".into(),
        ));
    }
    let archived = json_bytes(&candidate)?;
    let attempt = &mut history[last];
    let state_changed = attempt.state != next;
    if attempt
        .state
        .validate_transition(JobState::ArtifactReceived)
        .is_ok()
    {
        attempt.transition(JobState::ArtifactReceived)?;
    }
    if attempt.state != next {
        attempt.transition(next)?;
    }
    let receipts = if state_changed {
        history_bytes_with_room(&history)?
    } else {
        json_bytes(&history)?
    };
    if let Some(active) = &active
        && active.attempt_id != candidate.attempt_id
    {
        archive_candidate(root, active)?;
    }
    if publish_original {
        write_bytes(&root.resolve(&candidate.artifact.relpath)?, &bytes, false)?;
    }
    write_bytes(&attempt_path, &archived, false)?;
    if !finalized {
        // An interrupted pointer write can be retried using the immutable attempt receipt.
        write_bytes(&history_path(root, &job.render_job_id)?, &receipts, true)?;
        if active.as_ref() != Some(&candidate) {
            write_bytes(&active_path, &archived, true)?;
        }
    }
    Ok(IngestOutcome::CandidateReady(candidate))
}

fn candidate_path(root: &WorkRoot, job_id: &str) -> ColorizerResult<PathBuf> {
    path(root, format!("jobs/{job_id}.candidate.json"))
}

fn attempt_candidate_path(
    root: &WorkRoot,
    job_id: &str,
    attempt_id: &str,
) -> ColorizerResult<PathBuf> {
    PageId::new(attempt_id)?;
    path(root, format!("jobs/{job_id}.{attempt_id}.candidate.json"))
}

fn archive_candidate(root: &WorkRoot, candidate: &ValidatedCandidate) -> ColorizerResult<()> {
    let path = attempt_candidate_path(root, &candidate.render_job_id, &candidate.attempt_id)?;
    write_json(&path, candidate, false)
}

fn close_attempt(
    root: &WorkRoot,
    job: &RenderJobRequest,
    history: &mut [RenderAttempt],
    next: JobState,
) -> ColorizerResult<()> {
    let attempt = history
        .last_mut()
        .ok_or_else(|| ColorizerError::Conflict("missing active attempt".into()))?;
    let active_path = candidate_path(root, &job.render_job_id)?;
    let active: Option<ValidatedCandidate> = optional_json(&active_path)?;
    let active = active
        .filter(|c| c.render_job_id == job.render_job_id && c.attempt_id == attempt.attempt_id);
    if attempt.state != next {
        attempt.transition(next)?;
        let receipts = json_bytes(&history)?;
        if let Some(candidate) = &active {
            archive_candidate(root, candidate)?;
        }
        write_bytes(&history_path(root, &job.render_job_id)?, &receipts, true)?;
    } else if let Some(candidate) = &active {
        archive_candidate(root, candidate)?;
    }
    if active.is_some() {
        fs::remove_file(active_path)?;
    }
    Ok(())
}

/// Read the active candidate only when its latest attempt is eligible for composition.
/// Callers needing a stable snapshot must hold the workspace lock.
pub fn load_eligible_candidate(
    root: &WorkRoot,
    render_job_id: &str,
) -> ColorizerResult<Option<ValidatedCandidate>> {
    Ok(load_eligible_image(root, render_job_id)?.map(|(candidate, _)| candidate))
}

/// Decode the exact original whose bytes and receipts were verified for this attempt.
/// Hold the workspace lock while selecting and composing a candidate.
pub fn load_eligible_image(
    root: &WorkRoot,
    render_job_id: &str,
) -> ColorizerResult<Option<(ValidatedCandidate, DynamicImage)>> {
    load_eligible_image_with_budget(root, render_job_id, None)
}

/// Admit encoded and decoded original buffers within the caller's remaining allowance.
pub fn load_eligible_image_with_budget(
    root: &WorkRoot,
    render_job_id: &str,
    buffer_bytes: Option<u64>,
) -> ColorizerResult<Option<(ValidatedCandidate, DynamicImage)>> {
    let job = read_request(root, render_job_id)?;
    let candidate: Option<ValidatedCandidate> =
        optional_json(&candidate_path(root, render_job_id)?)?;
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    validate_job_references(root, &job)?;
    let history = read_history(root, &job)?;
    let Some(attempt) = history.last() else {
        return Ok(None);
    };
    if candidate.render_job_id != render_job_id
        || attempt.attempt_id != candidate.attempt_id
        || attempt.state != JobState::Validated
    {
        return Ok(None);
    }
    validate_successful_attempt(root, &job, &history, attempt)?;
    let archive_path = attempt_candidate_path(root, render_job_id, &candidate.attempt_id)?;
    let archived: Option<ValidatedCandidate> = optional_json(&archive_path)?;
    if archived.as_ref().is_some_and(|saved| saved != &candidate)
        || candidate.guide_provenance.is_some() && archived.is_none()
    {
        return Err(ColorizerError::Conflict(
            "host candidate receipts disagree".into(),
        ));
    }
    let image = verified_pixels(root, &job, &candidate, buffer_bytes)?;
    Ok(Some((candidate, image)))
}

/// Verify the successful original used by a current render against its attempt's capabilities.
/// Hold the workspace lock.
pub fn verify_render_ingestion(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<ValidatedCandidate> {
    job.validate()?;
    let job_id = &job.render_job_id;
    validate_job_inputs(root, project, job)?;
    if let Some((_, error)) = stale_job_context(project, job) {
        return Err(error);
    }
    let history = read_history(root, job)?;
    let attempt = history
        .last()
        .ok_or_else(|| ColorizerError::MissingArtifact("host attempt".into()))?;
    validate_successful_attempt(root, job, &history, attempt)?;
    let active: Option<ValidatedCandidate> = optional_json(&candidate_path(root, job_id)?)?;
    let archived: Option<ValidatedCandidate> =
        optional_json(&attempt_candidate_path(root, job_id, &attempt.attempt_id)?)?;
    if active
        .as_ref()
        .zip(archived.as_ref())
        .is_some_and(|(a, b)| a != b)
    {
        return Err(ColorizerError::Conflict(
            "host candidate receipts disagree".into(),
        ));
    }
    if archived.is_none()
        && active
            .as_ref()
            .is_some_and(|a| a.guide_provenance.is_some())
    {
        return Err(ColorizerError::MissingArtifact(
            "projected guide attempt receipt".into(),
        ));
    }
    let candidate = active.or(archived).ok_or_else(|| {
        ColorizerError::MissingArtifact("successful host original receipt".into())
    })?;
    if candidate.attempt_id != attempt.attempt_id {
        return Err(ColorizerError::DigestMismatch(
            "validated host original receipt".into(),
        ));
    }
    verified_pixels(root, job, &candidate, None)?;
    Ok(candidate)
}

fn validate_successful_attempt(
    root: &WorkRoot,
    job: &RenderJobRequest,
    history: &[RenderAttempt],
    attempt: &RenderAttempt,
) -> ColorizerResult<()> {
    validate_history_events(job, history)?;
    if !matches!(
        attempt.state,
        JobState::Validated | JobState::Composed | JobState::ReviewRequired | JobState::Accepted
    ) {
        return Err(ColorizerError::Conflict(
            "no successful host attempt".into(),
        ));
    }
    validate_attempt_route(root, job, &attempt.capabilities)
}

// An event sequence starting at the submission intent can only reach the
// successful states above by passing through ArtifactReceived and Validated.
pub(crate) fn validate_intent(attempt: &RenderAttempt) -> ColorizerResult<()> {
    let mut state = JobState::AwaitingHostRender;
    if attempt
        .events
        .first()
        .is_none_or(|e| e.state != state || e.recorded_utc != attempt.created_utc)
    {
        return Err(ColorizerError::Conflict(
            "host attempt intent mismatch".into(),
        ));
    }
    for event in &attempt.events[1..] {
        if event.kind != AttemptEventKind::Transition {
            return Err(ColorizerError::Conflict(
                "unexpected host attempt event".into(),
            ));
        }
        state.validate_transition(event.state)?;
        state = event.state;
    }
    let caps = &attempt.capabilities;
    if caps.original_retrieval != CapabilitySupport::Supported {
        return Err(ColorizerError::Validation(
            "host original retrieval not supported".into(),
        ));
    }
    caps.validate()
}

fn verified_pixels(
    root: &WorkRoot,
    job: &RenderJobRequest,
    candidate: &ValidatedCandidate,
    buffer_bytes: Option<u64>,
) -> ColorizerResult<DynamicImage> {
    let transform = effective_transform(job, candidate.declared_transform.as_ref())?;
    let VerifiedArtifact {
        artifact,
        digest,
        image,
        bytes,
    } = verify_artifact(
        root,
        &candidate.artifact,
        transform,
        candidate.declared_transform.is_some(),
        buffer_bytes,
    )?;
    drop(bytes);
    let guide_budget =
        buffer_bytes.map(|bytes| bytes.saturating_sub(image.as_bytes().len() as u64));
    crate::guide::verify_stored(root, candidate, &digest, job, transform, guide_budget)?;
    if candidate.render_job_id != job.render_job_id
        || candidate.artifact.role != job.expected_role
        || candidate.artifact != artifact
        || candidate.sha256 != digest
        || !artifact
            .format
            .as_ref()
            .is_some_and(|ext| artifact.relpath.as_str() == format!("candidates/{digest}.{ext}"))
    {
        return Err(ColorizerError::DigestMismatch(
            "validated host original receipt".into(),
        ));
    }
    Ok(image)
}

fn quarantine(reason: &str) -> IngestOutcome {
    IngestOutcome::Quarantined {
        reasons: vec![reason.into()],
    }
}
fn effective_transform<'a>(
    job: &'a RenderJobRequest,
    declared: Option<&'a CoordinateTransform>,
) -> ColorizerResult<&'a CoordinateTransform> {
    let Some(transform) = declared else {
        return Ok(&job.transform);
    };
    transform.validate()?;
    ResultArtifact::validate_dimensions(transform.dst_width, transform.dst_height)?;
    let [_, _, w, h] = job.crop_rect;
    if (transform.src_width, transform.src_height) != (w, h) {
        return Err(ColorizerError::Validation(
            "declared transform does not match the job source crop".into(),
        ));
    }
    Ok(transform)
}

struct VerifiedArtifact {
    artifact: ResultArtifact,
    digest: Sha256Digest,
    bytes: Vec<u8>,
    image: DynamicImage,
}

fn verify_artifact(
    root: &WorkRoot,
    artifact: &ResultArtifact,
    transform: &CoordinateTransform,
    has_declared_transform: bool,
    buffer_bytes: Option<u64>,
) -> ColorizerResult<VerifiedArtifact> {
    if !artifact.is_original {
        return Err(ColorizerError::Validation(
            "preview and thumbnail artifacts are not allowed".into(),
        ));
    }
    let artifact_path = root.resolve(&artifact.relpath)?;
    let mut encoded_limit = ResultArtifact::MAX_BYTES;
    if let Some(budget) = buffer_bytes {
        let (w, h) = artifact
            .width
            .zip(artifact.height)
            .unwrap_or((transform.dst_width, transform.dst_height));
        let error = || ColorizerError::BudgetExhausted("encoded and decoded host original".into());
        let decoded = u64::from(w)
            .checked_mul(u64::from(h))
            .and_then(|pixels| pixels.checked_mul(16))
            .ok_or_else(error)?;
        encoded_limit = encoded_limit.min(budget.checked_sub(decoded).ok_or_else(error)?);
        if fs::metadata(&artifact_path)?.len() > encoded_limit {
            return Err(error());
        }
    }
    let bytes = read_bounded(&artifact_path, encoded_limit)?;
    let mut reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let format = reader
        .format()
        .ok_or_else(|| ColorizerError::UnsupportedInput("unrecognized image format".into()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(ResultArtifact::MAX_AXIS);
    limits.max_image_height = Some(ResultArtifact::MAX_AXIS);
    limits.max_alloc = Some(buffer_bytes.map_or(256 << 20, |limit| {
        (256 << 20).min(limit.saturating_sub(bytes.len() as u64))
    }));
    let mut metadata = ImageReader::with_format(Cursor::new(&bytes), format);
    metadata.limits(limits.clone());
    let (w, h) = metadata.into_dimensions().map_err(image_error)?;
    ResultArtifact::validate_dimensions(w, h)?;
    if (has_declared_transform || artifact.role != ArtifactRole::PaletteSheet)
        && (w, h) != (transform.dst_width, transform.dst_height)
    {
        return Err(ColorizerError::Validation(
            "image dimensions do not match the declared transform".into(),
        ));
    }
    if buffer_bytes
        .is_some_and(|limit| bytes.len() as u64 + 16 * u64::from(w) * u64::from(h) > limit)
    {
        return Err(ColorizerError::BudgetExhausted(
            "encoded and decoded host original".into(),
        ));
    }
    colorizer_vision::still::inspect_still(&bytes, format)?;
    reader.limits(limits);
    let image = match colorizer_vision::still::split_jpeg_pixels(&bytes, format, (w, h))? {
        Some(pixels) => pixels,
        None => reader.decode().map_err(image_error)?,
    };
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
    Ok(VerifiedArtifact {
        artifact,
        digest,
        bytes,
        image,
    })
}
fn image_error(error: image::ImageError) -> ColorizerError {
    ColorizerError::Validation(format!("invalid original image: {error}"))
}
