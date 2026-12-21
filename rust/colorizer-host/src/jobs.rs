use crate::{PromptPack, RouteSelection, build_prompt_pack, select_capability_route, store::*};
use colorizer_ir::*;
use std::collections::{BTreeMap, BTreeSet};

/// A single physical patch may supply more than one user-labelled association.
fn attachment_count(refs: &[JobReferenceInput]) -> usize {
    refs.iter()
        .map(|r| (&r.relpath, &r.sha256))
        .collect::<BTreeSet<_>>()
        .len()
}

mod prepare;
pub use prepare::{
    prepare_jobs, prepare_jobs_with_target_size, prepare_workspace_jobs,
    prepare_workspace_jobs_with_check,
};
mod history_room;
mod orphan_attempt;
pub(crate) use history_room::history_bytes_with_room;

/// Pending pages shared by capability planning, input checks and job creation.
pub fn pages_needing_jobs(project: &Project) -> impl Iterator<Item = &Page> {
    project.pages.iter().filter(move |page| {
        project.status != ProjectStatus::Completed
            && page.classification != PageClassification::Colored
            && !page.has_current_review()
    })
}

#[derive(Default)]
struct EvidenceCache {
    bank: Option<BTreeMap<String, ReferenceRecord>>,
    checked: BTreeSet<(RelativeWorkPath, Sha256Digest)>,
    needs_palette: bool,
}

pub fn planned_attachment_count(
    root: &WorkRoot,
    project: &Project,
    bible: &ColorBible,
) -> ColorizerResult<usize> {
    project.validate()?;
    bible.validate_locked_revision(project.color_bible_rev)?;
    let mut cache = EvidenceCache::default();
    let mut max = 0;
    for page in pages_needing_jobs(project) {
        let (references, _) = input_bindings(root, project, bible, page, &mut cache)?;
        max = max.max(attachment_count(&references));
    }
    Ok(max)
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
    let count = planned_attachment_count(root, project, color_bible)?;
    select_capability_route(caps, mode, count)
}

fn input_bindings(
    root: &WorkRoot,
    project: &Project,
    bible: &ColorBible,
    page: &Page,
    cache: &mut EvidenceCache,
) -> ColorizerResult<(Vec<JobReferenceInput>, Vec<RegionColorMapping>)> {
    let current = crate::current_regions::CurrentRegions::load(root, project, page)?;
    let mut required = BTreeMap::<_, BTreeSet<_>>::new();
    let mut mappings = BTreeMap::new();
    let mut material_entries = 0usize;
    for character in &bible.characters {
        for anchor in &character.anchors {
            if let Some(scope) = &anchor.scope {
                if scope.page_id != page.page_id {
                    continue;
                }
                current
                    .as_ref()
                    .ok_or_else(|| ColorizerError::MissingArtifact("current mask manifest".into()))?
                    .validate_scope(page, scope, &anchor.target_region_id)?;
            }
            let swatch = character
                .swatches
                .get(&anchor.swatch_key)
                .filter(|s| s.status == ReviewStatus::Approved && anchor.verified)
                .ok_or_else(|| {
                    ColorizerError::Validation("unverified palette region binding".into())
                })?;
            let mut mapping = RegionColorMapping {
                target: anchor.scope.as_ref().map(|s| s.target.clone()),
                materials: Vec::new(),
                selected_material_ref_id: None,
                region_id: anchor.target_region_id.clone(),
                character_id: Some(character.character_id.clone()),
                state_id: Some(character.state_id.clone()),
                swatch_key: swatch.key.clone(),
                srgb: swatch.srgb,
            };
            if let Some(rows) = &current
                && !rows.bind_anchor(&mut mapping)?
            {
                continue;
            }
            // Count and copy profiles only after the current page accepts the binding.
            material_entries = material_entries.saturating_add(swatch.materials.len());
            if material_entries > 16_384 {
                return Err(ColorizerError::BudgetExhausted(
                    "material entries per page".into(),
                ));
            }
            mapping.materials.clone_from(&swatch.materials);
            if let Some(material) = swatch
                .materials
                .iter()
                .find(|material| material.ref_id == anchor.reference_id)
            {
                if material.source_crop != anchor.reference_crop {
                    return Err(ColorizerError::Conflict(
                        "selected material crop differs from the approved region".into(),
                    ));
                }
                mapping.selected_material_ref_id = Some(material.ref_id.clone());
            }
            for id in std::iter::once(&anchor.reference_id).chain(&swatch.evidence_ids) {
                required.entry(id.as_str()).or_default().insert((
                    character.character_id.as_str(),
                    character.state_id.as_str(),
                    swatch.key.as_str(),
                ));
            }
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
        if cache.bank.is_none() {
            let bank: ReferenceBankFile = read_json(&path(root, "references/bank.json")?)?;
            if bank.schema_version != SCHEMA_VERSION {
                return Err(ColorizerError::SchemaVersion(bank.schema_version));
            }
            let mut records = BTreeMap::new();
            for r in bank.records {
                if records.insert(r.ref_id.clone(), r).is_some() {
                    return Err(ColorizerError::DuplicateKey("reference evidence ID".into()));
                }
            }
            cache.bank = Some(records);
        }
        let records = cache
            .bank
            .as_ref()
            .ok_or_else(|| ColorizerError::MissingArtifact("approved reference bank".into()))?;
        for (id, bindings) in required {
            let r = records
                .get(id)
                .filter(|r| {
                    bindings
                        .iter()
                        .all(|&(c, s, p)| r.approves_binding(c, s, p))
                })
                .ok_or_else(|| {
                    ColorizerError::MissingArtifact("approved palette evidence".into())
                })?;
            if !r.local_relpath.as_str().starts_with("references/")
                || (cache
                    .checked
                    .insert((r.local_relpath.clone(), r.sha256.clone()))
                    && Sha256Digest::from_bounded_file(
                        root.resolve(&r.local_relpath)?,
                        Page::MAX_INPUT_BYTES,
                    )? != r.sha256)
            {
                return Err(ColorizerError::DigestMismatch("palette evidence".into()));
            }
            let material = mappings.values().find_map(|owner| {
                owner
                    .materials
                    .iter()
                    .find(|m| m.ref_id == id)
                    .map(|m| (owner, m))
            });
            if material.is_some_and(|(owner, m)| {
                owner.character_id != r.character_id
                    || owner.state_id != r.state_id
                    || r.part.as_deref() != Some(owner.swatch_key.as_str())
                    || r.local_relpath.as_str()
                        != format!("references/material-{}.png", m.patch_sha256)
                    || m.patch_sha256 != r.sha256
                    || Some(m.source_crop) != r.crop_rect
                    || r.priority != 0
                    || r.source_type != ReferenceSourceType::UserLocked
            }) {
                return Err(ColorizerError::Conflict(
                    "material evidence differs from locked palette".into(),
                ));
            }
            refs.push(JobReferenceInput {
                ref_id: r.ref_id.clone(),
                relpath: r.local_relpath.clone(),
                sha256: r.sha256.clone(),
                role: if material.is_some() {
                    "character_material_patch"
                } else {
                    "palette_evidence"
                }
                .into(),
                priority: r.priority,
            });
        }
        refs.sort_by_key(|r| r.priority);
    }
    if let Some(current) = current {
        current.add_reviewed_colors(&bible.characters, &mut mappings)?;
        // Admission must recheck named page bindings against a trusted workspace palette.
        cache.needs_palette |= mappings
            .values()
            .any(|mapping| mapping.character_id.is_some());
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
    let request_sha256 = job.managed_request_digest()?;
    if history.len() > job.attempt_budget as usize
        || history.iter().enumerate().any(|(i, a)| {
            a.render_job_id != job.render_job_id
                || a.attempt_id != format!("attempt-{:04}", i + 1)
                || a.job_revision != 1
                || a.request_sha256 != request_sha256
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

pub(crate) fn validate_history_events(
    job: &RenderJobRequest,
    history: &[RenderAttempt],
) -> ColorizerResult<()> {
    for (index, attempt) in history.iter().enumerate() {
        if index + 1 < history.len() && !attempt.state.is_closed_unaccepted() {
            return Err(ColorizerError::Conflict(format!(
                "render job {} attempt {} was not closed before the next reservation",
                job.render_job_id, attempt.attempt_id
            )));
        }
        crate::ingest::validate_intent(attempt).map_err(|error| {
            ColorizerError::Conflict(format!(
                "render job {} attempt {} has invalid history: {error}",
                job.render_job_id, attempt.attempt_id
            ))
        })?;
    }
    Ok(())
}

/// Load a request's complete history and reconcile its candidate receipts before reservation or recovery.
pub fn read_validated_history(
    root: &WorkRoot,
    job: &RenderJobRequest,
) -> ColorizerResult<Vec<RenderAttempt>> {
    validated_history(root, job, false)
}

fn validated_history(
    root: &WorkRoot,
    job: &RenderJobRequest,
    for_reservation: bool,
) -> ColorizerResult<Vec<RenderAttempt>> {
    job.validate()?;
    let history = read_history(root, job)?;
    validate_history_events(job, &history)?;
    orphan_attempt::check_receipts(root, job, &history, for_reservation)?;
    Ok(history)
}
pub(crate) fn validate_job_inputs(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    let approved_cast = colorizer_ir::cast::approved_cast_for_job(root, project)?;
    if approved_cast.as_ref().map(|cast| cast.packet_sha256()) != job.cast_approval_sha256.as_ref()
    {
        return Err(ColorizerError::StaleCastApproval);
    }
    if let Some(cast) = &approved_cast {
        validate_mapping_appearances(cast, &job.region_mappings)?;
        for mapping in &job.region_mappings {
            for material in &mapping.materials {
                cast.material_source(
                    mapping.character_id.as_deref().unwrap_or(""),
                    mapping.state_id.as_deref().unwrap_or(""),
                    material,
                )?;
            }
        }
    }
    let page = project
        .pages
        .iter()
        .find(|p| p.page_id == job.page_id)
        .ok_or_else(|| ColorizerError::Conflict("job page no longer exists".into()))?;
    let reason = "canonical source integrity check failed";
    let digest = root
        .resolve(&page.canonical_relpath)
        .and_then(|p| Sha256Digest::from_bounded_file(p, Page::MAX_INPUT_BYTES));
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

fn validate_mapping_appearances(
    cast: &cast::ApprovedCast,
    mappings: &[RegionColorMapping],
) -> ColorizerResult<()> {
    for mapping in mappings {
        match (&mapping.character_id, &mapping.state_id) {
            (Some(character), Some(state)) => {
                cast.sheet_for(character, state)?;
            }
            (None, None) => {}
            _ => {
                return Err(ColorizerError::Validation(format!(
                    "incomplete cast appearance for host region {}",
                    mapping.region_id
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_job_references(
    root: &WorkRoot,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    let mut rasters = BTreeSet::new();
    for t in job.region_mappings.iter().filter_map(|m| m.target.as_ref()) {
        if rasters.insert((&t.labels_relpath, &t.labels_sha256))
            && Sha256Digest::from_bounded_file(
                root.resolve(&t.labels_relpath)?,
                Page::MAX_PNG_BYTES,
            )? != t.labels_sha256
        {
            return Err(ColorizerError::DigestMismatch(
                "character target labels".into(),
            ));
        }
    }
    for reference in &job.references {
        let reason = "reference integrity check failed";
        let digest = root
            .resolve(&reference.relpath)
            .and_then(|p| Sha256Digest::from_bounded_file(p, Page::MAX_INPUT_BYTES));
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

fn prepared_route(
    root: &WorkRoot,
    job: &RenderJobRequest,
    fresh: bool,
) -> ColorizerResult<RouteSelection> {
    let job_id = &job.render_job_id;
    let prompt: PromptPack = read_json(&path(root, format!("jobs/{job_id}.prompt.json"))?)?;
    let has_materials = job.region_mappings.iter().any(|m| !m.materials.is_empty());
    if (prompt.route == RouteSelection::PaletteOnlyFallback)
        != (job.expected_role == ArtifactRole::PaletteSheet)
        || ((has_materials || fresh) && build_prompt_pack(job, prompt.route)? != prompt)
        || prompt.prompt != job.prompt_text
        || prompt.forbidden_changes != job.forbidden_changes
    {
        return Err(ColorizerError::Conflict(
            "host route changed; prepare a new job".into(),
        ));
    }
    Ok(prompt.route)
}

fn check_host_route(
    job: &RenderJobRequest,
    caps: &HostCapabilities,
    prepared: RouteSelection,
) -> ColorizerResult<()> {
    if select_capability_route(caps, job.mode, attachment_count(&job.references))? != prepared {
        return Err(ColorizerError::Conflict(
            "host route changed; prepare a new job".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_attempt_route(
    root: &WorkRoot,
    job: &RenderJobRequest,
    caps: &HostCapabilities,
) -> ColorizerResult<()> {
    check_host_route(job, caps, prepared_route(root, job, false)?)
}

fn validate_submission_bindings(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    let page = project
        .pages
        .iter()
        .find(|page| page.page_id == job.page_id)
        .ok_or_else(|| ColorizerError::Conflict("job page no longer exists".into()))?;
    if job.source_dims != [page.width, page.height]
        || (project.scene_context_rev.is_some() && !job.covers_page(page))
    {
        return Err(ColorizerError::Conflict(
            "request differs from the current page geometry. Prepare a new job".into(),
        ));
    }
    let (references, mut current) = if let Some(bible) =
        optional_json::<ColorBible>(&path(root, "color-bible.json")?)?
    {
        bible.validate_locked_revision(project.color_bible_rev)?;
        input_bindings(root, project, &bible, page, &mut EvidenceCache::default())?
    } else {
        // Library callers may provide a palette only in memory. Anonymous colors come
        // from the reviewed masks and must still be checked, even on the palette route.
        if project.cast_scope_active
            || job.cast_approval_sha256.is_some()
            || job.region_mappings.iter().any(|m| !m.materials.is_empty())
            || job
                .references
                .iter()
                .any(|r| r.role == "character_material_patch")
            || path(root, format!("references/palette-{}.json", job.palette_rev))?.try_exists()?
        {
            return Err(ColorizerError::MissingArtifact(
                "current locked palette".into(),
            ));
        }
        let regions = crate::current_regions::CurrentRegions::load(root, project, page)?;
        if regions.is_none()
            && job.region_mappings.iter().all(|m| {
                let anonymous = m.character_id.is_none() && m.state_id.is_none();
                m.target.is_none() && !(anonymous && m.swatch_key == "manual-rgb")
            })
        {
            // Legacy standalone exchanges have no local mask files or direct RGB bindings.
            return Ok(());
        }
        let mut mappings = BTreeMap::new();
        regions
            .ok_or_else(|| ColorizerError::MissingArtifact("current mask manifest".into()))?
            .add_reviewed_colors(&[], &mut mappings)?;
        (Vec::new(), mappings.into_values().collect())
    };
    if job.expected_role == ArtifactRole::PaletteSheet {
        for mapping in &mut current {
            mapping.target = None;
        }
    }
    let mut required: BTreeMap<_, _> = current
        .iter()
        .map(|mapping| (&mapping.region_id, mapping))
        .collect();
    for mapping in &job.region_mappings {
        let Some(approved) = required.remove(&mapping.region_id) else {
            return Err(ColorizerError::Conflict(format!(
                "selected material differs from the approved region {}; prepare a new job",
                mapping.region_id
            )));
        };
        if mapping.materials.is_empty() && mapping == approved {
            continue;
        }
        if mapping.materials.is_empty() {
            let reason = if approved.materials.is_empty() {
                "job differs from the approved color or target for region"
            } else {
                "job is missing the approved material for region"
            };
            return Err(ColorizerError::Conflict(format!(
                "{reason} {}; prepare a new job",
                mapping.region_id
            )));
        }
        let selected = match (
            mapping.selected_material_ref_id.as_deref(),
            mapping.materials.as_slice(),
        ) {
            (Some(selected), _) => selected,
            (None, [material]) => material.ref_id.as_str(),
            (None, _) => {
                return Err(ColorizerError::Conflict(
                    "ambiguous legacy material selection; prepare a new job".into(),
                ));
            }
        };
        let target_matches = if job.expected_role == ArtifactRole::PaletteSheet {
            mapping.target.is_none()
        } else {
            approved.target == mapping.target
        };
        let matches = approved.character_id == mapping.character_id
            && approved.state_id == mapping.state_id
            && approved.swatch_key == mapping.swatch_key
            && approved.srgb == mapping.srgb
            && approved.materials == mapping.materials
            && approved.selected_material_ref_id.as_deref() == Some(selected)
            && target_matches;
        if !matches {
            return Err(ColorizerError::Conflict(format!(
                "selected material differs from the approved region {}; prepare a new job",
                mapping.region_id
            )));
        }
    }
    if let Some((region, mapping)) = required.first_key_value() {
        let missing = if mapping.materials.is_empty() {
            "region"
        } else {
            "material for region"
        };
        return Err(ColorizerError::Conflict(format!(
            "job is missing the approved {missing} {region}; prepare a new job"
        )));
    }
    let actual_refs: BTreeMap<_, _> = job
        .references
        .iter()
        .map(|reference| (&reference.ref_id, reference))
        .collect();
    let approved_refs: BTreeMap<_, _> = references
        .iter()
        .map(|reference| (&reference.ref_id, reference))
        .collect();
    if actual_refs != approved_refs {
        return Err(ColorizerError::Conflict(
            "reference attachments differ from the approved regions; prepare a new job".into(),
        ));
    }
    Ok(())
}

/// Check the saved request under the caller's workspace lock, without reserving an attempt.
fn submission_route(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<RouteSelection> {
    if project
        .pages
        .iter()
        .any(|p| p.page_id == job.page_id && p.has_current_review())
    {
        return Err(ColorizerError::Conflict(format!(
            "page {} already has a current review. Run repair reopen before a new attempt",
            job.page_id
        )));
    }
    validate_job_inputs(root, project, job)?;
    if let Some((_, error)) = stale_job_context(project, job) {
        return Err(error);
    }
    validate_submission_bindings(root, project, job)?;
    let route = prepared_route(root, job, true)?;
    if route == RouteSelection::AwaitingHostRender {
        return Err(ColorizerError::Conflict(
            "job is waiting for a capable host; prepare a new job before submission".into(),
        ));
    }
    Ok(route)
}

/// Reconcile historical attempts, then check whether each unused or retryable request can still run.
/// The caller holds the lock used to read the project, requests and receipts.
pub fn recover_host_jobs(
    root: &WorkRoot,
    project: &Project,
    jobs: &[RenderJobRequest],
    attempts: &[RenderAttempt],
) -> ColorizerResult<RecoveryPlan> {
    recover_host_jobs_with_check(root, project, jobs, attempts, |_, _| Ok(()))
}

/// Check the caller's local rendering inputs only for jobs eligible for a fresh attempt.
pub fn recover_host_jobs_with_check(
    root: &WorkRoot,
    project: &Project,
    jobs: &[RenderJobRequest],
    attempts: &[RenderAttempt],
    mut check: impl FnMut(&Project, &RenderJobRequest) -> ColorizerResult<()>,
) -> ColorizerResult<RecoveryPlan> {
    reconcile_recovery_with(project, jobs, attempts, |job| {
        submission_route(root, project, job)?;
        check(project, job)
    })
}

pub fn begin_attempt(
    root: &WorkRoot,
    job_id: &str,
    caps: &HostCapabilities,
) -> ColorizerResult<RenderAttempt> {
    begin_attempt_with_check(root, job_id, caps, |_, _| Ok(()))
}

/// Validate the caller's local inputs under the same lock as the reservation.
pub fn begin_attempt_with_check(
    root: &WorkRoot,
    job_id: &str,
    caps: &HostCapabilities,
    check: impl FnOnce(&Project, &RenderJobRequest) -> ColorizerResult<()>,
) -> ColorizerResult<RenderAttempt> {
    let lock = root.lock()?;
    let project = load_project_unlocked(root)?;
    let job = read_request(root, job_id)?;
    let route = submission_route(root, &project, &job)?;
    check(&project, &job)?;
    if caps.original_retrieval != CapabilitySupport::Supported {
        return Err(ColorizerError::Conflict(
            "prove original artifact retrieval before beginning a host attempt".into(),
        ));
    }
    let mut history = validated_history(root, &job, true)?;
    check_host_route(&job, caps, route)?;
    let attempt = RenderAttempt::begin(
        &job,
        format!("attempt-{:04}", history.len() + 1),
        1,
        caps.clone(),
        &history,
    )?;
    history.push(attempt.clone());
    let observation = json_bytes(caps)?;
    let receipts = history_bytes_with_room(&history)?;
    with_host_attempt_transaction(root, &lock, job_id, || {
        write_bytes(&path(root, "host-capabilities.json")?, &observation, true)?;
        write_bytes(&history_path(root, job_id)?, &receipts, true)?;
        Ok(attempt)
    })
}
