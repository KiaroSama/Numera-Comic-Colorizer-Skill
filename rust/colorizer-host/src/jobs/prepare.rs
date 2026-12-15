use super::*;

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
    prepare_locked(
        root,
        &lock,
        project,
        caps,
        (color_bible, style_lock),
        mode,
        target_size,
    )
}

/// Read the persisted project, palette and style under the lock that publishes the job batch.
pub fn prepare_workspace_jobs(
    root: &WorkRoot,
    caps: &HostCapabilities,
    mode: ColorMode,
    target_size: Option<(u32, u32)>,
) -> ColorizerResult<Vec<RenderJobRequest>> {
    prepare_workspace_jobs_with_check(root, caps, mode, target_size, |_| Ok(()))
}

/// Validate additional workspace inputs while holding the same lock used to
/// publish the immutable requests. An invalid page prevents the entire batch.
pub fn prepare_workspace_jobs_with_check(
    root: &WorkRoot,
    caps: &HostCapabilities,
    mode: ColorMode,
    target_size: Option<(u32, u32)>,
    check: impl FnOnce(&Project) -> ColorizerResult<()>,
) -> ColorizerResult<Vec<RenderJobRequest>> {
    let lock = root.lock()?;
    let project = load_project_unlocked(root)?;
    check(&project)?;
    let color_bible = read_json(&path(root, "color-bible.json")?)?;
    let style_lock = read_json(&path(root, "style-lock.json")?)?;
    prepare_locked(
        root,
        &lock,
        &project,
        caps,
        (&color_bible, &style_lock),
        mode,
        target_size,
    )
}

fn prepare_locked(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    caps: &HostCapabilities,
    (color_bible, style_lock): (&ColorBible, &StyleLock),
    mode: ColorMode,
    target_size: Option<(u32, u32)>,
) -> ColorizerResult<Vec<RenderJobRequest>> {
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
    color_bible.validate_locked_revision(project.color_bible_rev)?;
    if let Some(cast) = &approved_cast {
        cast.validate_palette(color_bible)?;
    }
    let mut evidence = EvidenceCache::default();
    let mut prepared = Vec::new();
    let mut missing = Vec::new();
    for page in pages {
        let (references, mut region_mappings) =
            input_bindings(root, project, color_bible, page, &mut evidence)?;
        if let Some(cast) = &approved_cast {
            validate_mapping_appearances(cast, &region_mappings)?;
        }
        let route = select_capability_route(caps, mode, attachment_count(&references))?;
        if route == RouteSelection::PaletteOnlyFallback {
            for mapping in &mut region_mappings {
                mapping.target = None;
            }
        }
        if Sha256Digest::from_bounded_file(
            root.resolve(&page.canonical_relpath)?,
            Page::MAX_INPUT_BYTES,
        )? != page.canonical_sha256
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

    // A standalone caller may have only an in-memory palette. For a named page
    // binding, begin_attempt must be able to look up the same approved swatch.
    if evidence.needs_palette || approved_cast.is_some() {
        let stored = optional_json::<ColorBible>(&path(root, "color-bible.json")?)?
            .ok_or_else(|| ColorizerError::MissingArtifact("current locked palette".into()))?;
        stored.validate_locked_revision(project.color_bible_rev)?;
        if stored.content_sha256 != color_bible.content_sha256 {
            return Err(ColorizerError::Conflict(
                "supplied palette differs from the current locked palette".into(),
            ));
        }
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
        with_artifact_transaction(root, lock, &missing, publish)
    }
}
