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
    let lock = root.lock()?;
    let mut pages = pages_needing_jobs(project).peekable();
    if pages.peek().is_none() {
        return Ok(Vec::new());
    }
    let approved_cast = colorizer_ir::cast::approved_cast(root, project)?;
    style_lock.validate()?;
    if project.style_lock_rev != Some(style_lock.revision) {
        return Err(ColorizerError::Validation(
            "job requires the current locked palette and style".into(),
        ));
    }
    validate_locked_palette(project, color_bible)?;
    if let Some(cast) = &approved_cast {
        cast.validate_palette(color_bible)?;
    }
    let mut evidence = EvidenceCache::default();
    let mut prepared = Vec::new();
    let mut missing = Vec::new();
    for page in pages {
        let (references, mut region_mappings) =
            input_bindings(root, color_bible, page, &mut evidence)?;
        if let Some(cast) = &approved_cast {
            validate_mapping_appearances(cast, &region_mappings)?;
        }
        let route = select_capability_route(caps, mode, attachment_count(&references))?;
        if route == RouteSelection::PaletteOnlyFallback {
            for mapping in &mut region_mappings {
                mapping.target = None;
            }
        }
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
            references,
            mask_rev,
            region_mappings,
            palette_rev: color_bible.revision,
            style_rev: style_lock.revision,
            scene_rev: project.scene_context_rev.unwrap_or(0),
            cast_approval_sha256: approved_cast
                .as_ref()
                .map(|cast| cast.packet_sha256().clone()),
            expected_role: if route == RouteSelection::PaletteOnlyFallback {
                ArtifactRole::PaletteSheet
            } else {
                ArtifactRole::ColorProposal
            },
            prompt_text: String::new(),
            forbidden_changes: Vec::new(),
            attempt_budget: DEFAULT_MAX_IMAGE_ATTEMPTS,
        };
        let PromptPack {
            prompt,
            forbidden_changes,
            ..
        } = build_prompt_pack(&job, route)?;
        job.prompt_text = prompt;
        job.forbidden_changes = forbidden_changes;
        let id = Sha256Digest::from_bytes(&serde_json::to_vec(&(
            &project.project_id,
            &job,
            &color_bible.content_sha256,
            &style_lock.content_sha256,
        ))?);
        job.render_job_id = format!("job-{id}");
        job.validate()?;
        let request = RelativeWorkPath::new(format!("jobs/{}.json", job.render_job_id))?;
        let prompt = RelativeWorkPath::new(format!("jobs/{}.prompt.json", job.render_job_id))?;
        for destination in [&request, &prompt] {
            if !root.resolve(destination)?.try_exists()? {
                missing.push(destination.clone());
            }
        }
        prepared.push((job, route, request, prompt));
    }

    let publish = || {
        let mut jobs = Vec::with_capacity(prepared.len());
        for (job, route, request_path, prompt_path) in prepared {
            let prompt = PromptPack {
                route,
                prompt: job.prompt_text.clone(),
                forbidden_changes: job.forbidden_changes.clone(),
            };
            write_json(&root.resolve(&prompt_path)?, &prompt, false)?;
            write_json(&root.resolve(&request_path)?, &job, false)?;
            jobs.push(job);
        }
        Ok(jobs)
    };
    if missing.is_empty() {
        publish()
    } else {
        with_artifact_transaction(root, &lock, &missing, publish)
    }
}

fn pages_needing_jobs(project: &Project) -> impl Iterator<Item = &Page> {
    project.pages.iter().filter(move |page| {
        project.status != ProjectStatus::Completed
            && page.classification != PageClassification::Colored
            && !(page.rendered_rev.is_some() && page.rendered_rev == page.review_rev)
    })
}

#[derive(Default)]
struct EvidenceCache {
    bank: Option<BTreeMap<String, ReferenceRecord>>,
    checked: BTreeSet<(RelativeWorkPath, Sha256Digest)>,
}

pub fn planned_attachment_count(
    root: &WorkRoot,
    project: &Project,
    bible: &ColorBible,
) -> ColorizerResult<usize> {
    project.validate()?;
    validate_locked_palette(project, bible)?;
    let mut cache = EvidenceCache::default();
    let mut max = 0;
    for page in pages_needing_jobs(project) {
        let (references, _) = input_bindings(root, bible, page, &mut cache)?;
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

fn validate_locked_palette(project: &Project, bible: &ColorBible) -> ColorizerResult<()> {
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
    Ok(())
}

fn input_bindings(
    root: &WorkRoot,
    bible: &ColorBible,
    page: &Page,
    cache: &mut EvidenceCache,
) -> ColorizerResult<(Vec<JobReferenceInput>, Vec<RegionColorMapping>)> {
    let current = crate::current_regions::CurrentRegions::load(root, page, bible)?;
    let mut required = BTreeSet::new();
    let mut mappings = BTreeMap::new();
    let mut masks = None;
    let mut labels_sha256 = None;
    let mut material_entries = 0usize;
    for character in &bible.characters {
        for anchor in &character.anchors {
            if let Some(scope) = &anchor.scope {
                if scope.page_id != page.page_id {
                    continue;
                }
                if masks.is_none() {
                    masks = Some(read_json(&path(
                        root,
                        format!("masks/{}.json", page.page_id),
                    )?)?);
                }
                scope.validate(page, masks.as_ref().expect("loaded mask"))?;
                if labels_sha256.is_none() {
                    labels_sha256 = Some(Sha256Digest::from_file(
                        root.resolve(&scope.target.labels_relpath)?,
                    )?);
                }
                if labels_sha256.as_ref() != Some(&scope.target.labels_sha256) {
                    return Err(ColorizerError::DigestMismatch(
                        "character target labels".into(),
                    ));
                }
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
            if current.as_ref().is_some_and(|rows| !rows.allows(&mapping)) {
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
            required.insert(anchor.reference_id.as_str());
            required.extend(swatch.evidence_ids.iter().map(String::as_str));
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
        let records = cache.bank.as_ref().expect("loaded bank");
        for id in required {
            let r = records
                .get(id)
                .filter(|r| r.status == ReviewStatus::Approved)
                .ok_or_else(|| {
                    ColorizerError::MissingArtifact("approved palette evidence".into())
                })?;
            if !r.local_relpath.as_str().starts_with("references/")
                || (cache
                    .checked
                    .insert((r.local_relpath.clone(), r.sha256.clone()))
                    && Sha256Digest::from_file(root.resolve(&r.local_relpath)?)? != r.sha256)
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
            && Sha256Digest::from_file(root.resolve(&t.labels_relpath)?)? != t.labels_sha256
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

fn prepared_route(root: &WorkRoot, job: &RenderJobRequest) -> ColorizerResult<RouteSelection> {
    let job_id = &job.render_job_id;
    let prompt: PromptPack = read_json(&path(root, format!("jobs/{job_id}.prompt.json"))?)?;
    let has_materials = job.region_mappings.iter().any(|m| !m.materials.is_empty());
    if (has_materials && build_prompt_pack(job, prompt.route)? != prompt)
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
    check_host_route(job, caps, prepared_route(root, job)?)
}

fn validate_submission_materials(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    let has_material_inputs = job
        .region_mappings
        .iter()
        .any(|mapping| !mapping.materials.is_empty() || mapping.target.is_some())
        || job
            .references
            .iter()
            .any(|reference| reference.role == "character_material_patch");
    let Some(bible) = optional_json(&path(root, "color-bible.json")?)? else {
        return if has_material_inputs
            || project.cast_scope_active
            || job.cast_approval_sha256.is_some()
        {
            Err(ColorizerError::MissingArtifact(
                "current locked palette".into(),
            ))
        } else {
            Ok(())
        };
    };
    validate_locked_palette(project, &bible)?;
    if !has_material_inputs
        && !bible
            .characters
            .iter()
            .flat_map(|state| &state.anchors)
            .any(|anchor| {
                anchor
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.page_id == job.page_id)
            })
    {
        return Ok(());
    }
    let page = project
        .pages
        .iter()
        .find(|page| page.page_id == job.page_id)
        .ok_or_else(|| ColorizerError::Conflict("job page no longer exists".into()))?;
    let (references, current) = input_bindings(root, &bible, page, &mut EvidenceCache::default())?;
    let mut required: BTreeMap<_, _> = current
        .iter()
        .filter(|mapping| !mapping.materials.is_empty())
        .map(|mapping| (&mapping.region_id, mapping))
        .collect();
    for mapping in &job.region_mappings {
        let Some(approved) = required.remove(&mapping.region_id) else {
            if mapping.materials.is_empty() {
                continue;
            }
            return Err(ColorizerError::Conflict(format!(
                "selected material differs from the approved region {}; prepare a new job",
                mapping.region_id
            )));
        };
        if mapping.materials.is_empty() {
            return Err(ColorizerError::Conflict(format!(
                "job is missing the approved material for region {}; prepare a new job",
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
    if let Some((region, _)) = required.first_key_value() {
        return Err(ColorizerError::Conflict(format!(
            "job is missing the approved material for region {region}; prepare a new job"
        )));
    }
    let actual_patches: BTreeMap<_, _> = job
        .references
        .iter()
        .filter(|reference| reference.role == "character_material_patch")
        .map(|reference| (&reference.ref_id, reference))
        .collect();
    let approved_patches: BTreeMap<_, _> = references
        .iter()
        .filter(|reference| reference.role == "character_material_patch")
        .map(|reference| (&reference.ref_id, reference))
        .collect();
    if actual_patches != approved_patches {
        return Err(ColorizerError::Conflict(
            "material attachments differ from the approved regions; prepare a new job".into(),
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
    validate_job_inputs(root, project, job)?;
    if let Some((_, error)) = stale_job_context(project, job) {
        return Err(error);
    }
    validate_submission_materials(root, project, job)?;
    let route = prepared_route(root, job)?;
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
    reconcile_recovery_with(project, jobs, attempts, |job| {
        submission_route(root, project, job).map(|_| ())
    })
}

pub fn begin_attempt(
    root: &WorkRoot,
    job_id: &str,
    caps: &HostCapabilities,
) -> ColorizerResult<RenderAttempt> {
    let lock = root.lock()?;
    let project = load_project_unlocked(root)?;
    let job = read_request(root, job_id)?;
    let route = submission_route(root, &project, &job)?;
    if caps.original_retrieval != CapabilitySupport::Supported {
        return Err(ColorizerError::Conflict(
            "prove original artifact retrieval before beginning a host attempt".into(),
        ));
    }
    let mut history = read_history(root, &job)?;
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
    let receipts = json_bytes(&history)?;
    with_host_attempt_transaction(root, &lock, job_id, || {
        write_bytes(&path(root, "host-capabilities.json")?, &observation, true)?;
        write_bytes(&history_path(root, job_id)?, &receipts, true)?;
        Ok(attempt)
    })
}
