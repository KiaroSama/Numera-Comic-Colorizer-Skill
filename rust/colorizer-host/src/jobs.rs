use crate::{PromptPack, RouteSelection, build_prompt_pack, select_capability_route, store::*};
use colorizer_ir::*;
use std::collections::{BTreeMap, BTreeSet};

pub fn prepare_jobs(
    project: &Project,
    root: &WorkRoot,
    caps: &HostCapabilities,
    color_bible: &ColorBible,
    style_lock: &StyleLock,
    mode: ColorMode,
) -> ColorizerResult<Vec<RenderJobRequest>> {
    prepare_jobs_with_target_size(project, root, caps, color_bible, style_lock, mode, None)
}

pub fn prepare_jobs_with_target_size(
    project: &Project,
    root: &WorkRoot,
    caps: &HostCapabilities,
    color_bible: &ColorBible,
    style_lock: &StyleLock,
    mode: ColorMode,
    target_size: Option<(u32, u32)>,
) -> ColorizerResult<Vec<RenderJobRequest>> {
    project.validate()?;
    if project.status == ProjectStatus::Completed {
        return Ok(Vec::new());
    }
    let _lock = root.lock()?;
    let mut jobs = Vec::new();
    let mut pages = project
        .pages
        .iter()
        .filter(|p| {
            p.classification != PageClassification::Colored
                && !(p.rendered_rev.is_some() && p.review_rev == p.rendered_rev)
        })
        .peekable();
    if pages.peek().is_none() {
        return Ok(jobs);
    }
    style_lock.validate()?;
    if project.style_lock_rev != Some(style_lock.revision) {
        return Err(ColorizerError::Validation(
            "job requires the current locked palette and style".into(),
        ));
    }
    let (references, region_mappings) = input_bindings(project, root, color_bible)?;
    let route = select_capability_route(caps, mode, references.len())?;
    for page in pages {
        if Sha256Digest::from_file(root.resolve(&page.canonical_relpath)?)? != page.canonical_sha256
        {
            return Err(ColorizerError::DigestMismatch("canonical source".into()));
        }
        let [w, h] = [page.width, page.height];
        let (dw, dh) = target_size.unwrap_or((w, h));
        let mask_rev = page
            .mask_rev
            .filter(|rev| *rev != 0)
            .ok_or_else(|| ColorizerError::MissingArtifact("current page mask".into()))?;
        let mut job = RenderJobRequest {
            schema_version: SCHEMA_VERSION,
            render_job_id: "job".into(),
            page_id: page.page_id.clone(),
            crop_rect: [0, 0, w, h],
            source_sha256: page.canonical_sha256.clone(),
            source_dims: [w, h],
            transform: CoordinateTransform::uniform_scale_pad(w, h, dw, dh)?,
            mode,
            references: references.clone(),
            mask_rev,
            region_mappings: region_mappings.clone(),
            palette_rev: color_bible.revision,
            style_rev: style_lock.revision,
            scene_rev: project.scene_context_rev.unwrap_or(0),
            expected_role: if route == RouteSelection::PaletteOnlyFallback {
                ArtifactRole::PaletteSheet
            } else {
                ArtifactRole::ColorProposal
            },
            prompt_text: String::new(),
            forbidden_changes: Vec::new(),
            attempt_budget: DEFAULT_MAX_IMAGE_ATTEMPTS,
        };
        let prompt = build_prompt_pack(&job, route)?;
        job.prompt_text = prompt.prompt.clone();
        job.forbidden_changes = prompt.forbidden_changes.clone();
        let id = Sha256Digest::from_bytes(&serde_json::to_vec(&(
            &project.project_id,
            &job,
            &color_bible.content_sha256,
            &style_lock.content_sha256,
        ))?);
        job.render_job_id = format!("job-{id}");
        job.validate()?;
        write_json(
            &path(root, format!("jobs/{}.prompt.json", job.render_job_id))?,
            &prompt,
            false,
        )?;
        write_json(&request_path(root, &job.render_job_id)?, &job, false)?;
        jobs.push(job);
    }
    Ok(jobs)
}

/// Select a route using the same verified palette bindings as job preparation.
/// Callers must hold the workspace lock while loading inputs and publishing the plan.
pub fn select_palette_route(
    project: &Project,
    root: &WorkRoot,
    caps: &HostCapabilities,
    color_bible: &ColorBible,
    mode: ColorMode,
) -> ColorizerResult<RouteSelection> {
    project.validate()?;
    let (references, _) = input_bindings(project, root, color_bible)?;
    select_capability_route(caps, mode, references.len())
}

fn input_bindings(
    project: &Project,
    root: &WorkRoot,
    bible: &ColorBible,
) -> ColorizerResult<(Vec<JobReferenceInput>, Vec<RegionColorMapping>)> {
    if bible.schema_version != SCHEMA_VERSION
        || !bible.locked
        || bible.revision == 0
        || project.color_bible_rev != Some(bible.revision)
    {
        return Err(ColorizerError::Validation(
            "job requires the current locked palette".into(),
        ));
    }
    let digest =
        Sha256Digest::from_bytes(&serde_json::to_vec(&(bible.revision, &bible.characters))?);
    if digest != bible.content_sha256 {
        return Err(ColorizerError::DigestMismatch("color bible".into()));
    }
    let mut required = BTreeSet::new();
    let mut mappings = BTreeMap::new();
    for character in &bible.characters {
        for anchor in &character.anchors {
            let swatch = character
                .swatches
                .get(&anchor.swatch_key)
                .filter(|s| s.status == ReviewStatus::Approved && anchor.verified)
                .ok_or_else(|| {
                    ColorizerError::Validation("unverified palette region binding".into())
                })?;
            required.insert(anchor.reference_id.as_str());
            required.extend(swatch.evidence_ids.iter().map(String::as_str));
            let mapping = RegionColorMapping {
                region_id: anchor.target_region_id.clone(),
                character_id: Some(character.character_id.clone()),
                state_id: Some(character.state_id.clone()),
                swatch_key: swatch.key.clone(),
                srgb: swatch.srgb,
            };
            if let Some(old) = mappings.insert(mapping.region_id.clone(), mapping.clone())
                && old != mapping
            {
                return Err(ColorizerError::Conflict(
                    "conflicting palette region bindings".into(),
                ));
            }
        }
    }
    let mut refs = Vec::new();
    if !required.is_empty() {
        let bank: ReferenceBankFile = read_json(&path(root, "references/bank.json")?)?;
        if bank.schema_version != SCHEMA_VERSION {
            return Err(ColorizerError::SchemaVersion(bank.schema_version));
        }
        for id in required {
            let mut records = bank.records.iter().filter(|r| r.ref_id == id);
            let r = records
                .next()
                .filter(|r| r.status == ReviewStatus::Approved)
                .ok_or_else(|| {
                    ColorizerError::MissingArtifact("approved palette evidence".into())
                })?;
            if records.next().is_some() {
                return Err(ColorizerError::DuplicateKey("reference evidence ID".into()));
            }
            if !r.local_relpath.as_str().starts_with("references/")
                || Sha256Digest::from_file(root.resolve(&r.local_relpath)?)? != r.sha256
            {
                return Err(ColorizerError::DigestMismatch("palette evidence".into()));
            }
            refs.push(JobReferenceInput {
                ref_id: r.ref_id.clone(),
                relpath: r.local_relpath.clone(),
                sha256: r.sha256.clone(),
                role: "palette_evidence".into(),
                priority: r.priority,
            });
        }
        refs.sort_by_key(|r| r.priority);
    }
    Ok((refs, mappings.into_values().collect()))
}
pub(crate) fn request_path(root: &WorkRoot, id: &str) -> ColorizerResult<std::path::PathBuf> {
    PageId::new(id)?;
    path(root, format!("jobs/{id}.json"))
}
pub(crate) fn history_path(root: &WorkRoot, id: &str) -> ColorizerResult<std::path::PathBuf> {
    PageId::new(id)?;
    path(root, format!("jobs/{id}.attempts.json"))
}
pub(crate) fn read_request(root: &WorkRoot, id: &str) -> ColorizerResult<RenderJobRequest> {
    let job: RenderJobRequest = read_json(&request_path(root, id)?)?;
    job.validate()?;
    if job.render_job_id != id {
        return Err(ColorizerError::Conflict(
            "job ID does not match its file".into(),
        ));
    }
    Ok(job)
}
pub(crate) fn read_history(
    root: &WorkRoot,
    job: &RenderJobRequest,
) -> ColorizerResult<Vec<RenderAttempt>> {
    let history: Vec<RenderAttempt> =
        optional_json(&history_path(root, &job.render_job_id)?)?.unwrap_or_default();
    if history.len() > job.attempt_budget as usize
        || history.iter().enumerate().any(|(i, a)| {
            a.render_job_id != job.render_job_id
                || a.attempt_id != format!("attempt-{:04}", i + 1)
                || a.job_revision != 1
                || a.events
                    .first()
                    .is_none_or(|e| e.kind != AttemptEventKind::SubmissionIntent)
                || a.events.last().is_none_or(|e| e.state != a.state)
        })
    {
        return Err(ColorizerError::Conflict(
            "attempt history does not match job".into(),
        ));
    }
    Ok(history)
}
pub(crate) fn validate_job_inputs(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    let page = project
        .pages
        .iter()
        .find(|p| p.page_id == job.page_id)
        .ok_or_else(|| ColorizerError::Conflict("job page no longer exists".into()))?;
    let reason = "canonical source integrity check failed";
    let digest = root
        .resolve(&page.canonical_relpath)
        .and_then(Sha256Digest::from_file);
    match digest {
        Ok(actual) if actual == page.canonical_sha256 && actual == job.source_sha256 => Ok(()),
        Ok(_) => Err(ColorizerError::DigestMismatch(format!(
            "{reason}: {}",
            page.page_id
        ))),
        Err(ColorizerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Err(
            ColorizerError::MissingArtifact(format!("{reason}: {} is missing", page.page_id)),
        ),
        Err(error) => Err(ColorizerError::Conflict(format!(
            "{reason}: {}: {error}",
            page.page_id
        ))),
    }?;
    validate_job_references(root, job)
}

pub(crate) fn validate_job_references(
    root: &WorkRoot,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    for reference in &job.references {
        let reason = "reference integrity check failed";
        let digest = root
            .resolve(&reference.relpath)
            .and_then(Sha256Digest::from_file);
        match digest {
            Ok(actual) if actual == reference.sha256 => (),
            Ok(_) => {
                return Err(ColorizerError::DigestMismatch(format!(
                    "{reason}: {}",
                    reference.ref_id
                )));
            }
            Err(ColorizerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ColorizerError::MissingArtifact(format!(
                    "{reason}: {} is missing",
                    reference.ref_id
                )));
            }
            Err(error) => {
                return Err(ColorizerError::Conflict(format!(
                    "{reason}: {}: {error}",
                    reference.ref_id
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn stale_job_context(
    project: &Project,
    job: &RenderJobRequest,
) -> Option<(&'static str, ColorizerError)> {
    let Some(page) = project.pages.iter().find(|p| p.page_id == job.page_id) else {
        let reason = "job page no longer exists";
        return Some((reason, ColorizerError::Conflict(reason.into())));
    };
    if page.canonical_sha256 != job.source_sha256 {
        let reason = "canonical source digest changed";
        return Some((reason, ColorizerError::Conflict(reason.into())));
    }
    [
        ("mask revision changed", job.mask_rev, page.mask_rev),
        (
            "palette revision changed",
            job.palette_rev,
            project.color_bible_rev,
        ),
        (
            "style revision changed",
            job.style_rev,
            project.style_lock_rev,
        ),
        (
            "scene revision changed",
            job.scene_rev,
            Some(project.scene_context_rev.unwrap_or(0)),
        ),
    ]
    .into_iter()
    .find_map(|(reason, expected, actual)| {
        (actual != Some(expected)).then_some((
            reason,
            ColorizerError::StaleRevision {
                expected,
                actual: actual.unwrap_or(0),
            },
        ))
    })
}

pub(crate) fn validate_attempt_route(
    root: &WorkRoot,
    job: &RenderJobRequest,
    caps: &HostCapabilities,
) -> ColorizerResult<()> {
    let route = select_capability_route(caps, job.mode, job.references.len())?;
    let job_id = &job.render_job_id;
    let prompt: PromptPack = read_json(&path(root, format!("jobs/{job_id}.prompt.json"))?)?;
    if route != prompt.route
        || prompt.prompt != job.prompt_text
        || prompt.forbidden_changes != job.forbidden_changes
    {
        return Err(ColorizerError::Conflict(
            "host route changed; prepare a new job".into(),
        ));
    }
    Ok(())
}

pub fn begin_attempt(
    root: &WorkRoot,
    job_id: &str,
    caps: &HostCapabilities,
) -> ColorizerResult<RenderAttempt> {
    let _lock = root.lock()?;
    let project = load_project_unlocked(root)?;
    let job = read_request(root, job_id)?;
    validate_job_inputs(root, &project, &job)?;
    if let Some((_, error)) = stale_job_context(&project, &job) {
        return Err(error);
    }
    let mut history = read_history(root, &job)?;
    validate_attempt_route(root, &job, caps)?;
    let attempt = RenderAttempt::begin(
        &job,
        format!("attempt-{:04}", history.len() + 1),
        1,
        caps.clone(),
        &history,
    )?;
    history.push(attempt.clone());
    write_json(&path(root, "host-capabilities.json")?, caps, true)?;
    write_json(&history_path(root, job_id)?, &history, true)?;
    Ok(attempt)
}
