use crate::{
    cli::{Jobs, Mode},
    files::*,
};
use colorizer_ir::*;
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(crate) fn plan(project_path: &Path, capabilities: &Path, mode: Mode) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let _lock = root.lock()?;
    let p = load_project_unlocked(&root)?;
    let caps: HostCapabilities = read(capabilities)?;
    let bible: Option<ColorBible> = optional(&path(&root, crate::cmd_palette::PALETTE)?)?;
    let route = match (p.color_bible_rev, bible) {
        (_, Some(bible)) => {
            colorizer_host::select_palette_route(&p, &root, &caps, &bible, mode.into())?
        }
        (None, None) => colorizer_host::select_capability_route(&caps, mode.into(), 0)?,
        (Some(_), None) => {
            return Err(ColorizerError::MissingArtifact(
                "current locked palette".into(),
            ));
        }
    };
    check_pending_inputs(&root, &p)?;
    let plan = json!({"schema_version":SCHEMA_VERSION,"project_revision":p.revision,"mode":ColorMode::from(mode),"route":route});
    crate::files::json(&root, "jobs/plan.json", &plan)?;
    Ok(plan)
}
fn parse_target_size(size: &str) -> ColorizerResult<(u32, u32)> {
    let dimension = |part: &str| {
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok().filter(|&value| value != 0)
    };
    size.split_once(['x', 'X'])
        .and_then(|(w, h)| Some((dimension(w)?, dimension(h)?)))
        .ok_or_else(|| invalid("target size must be WIDTHxHEIGHT with positive integer dimensions"))
}

// Before palette lock a plan describes host capabilities only. Standalone
// exchanges may carry the palette and style in memory without a saved scene.
fn check_pending_inputs(root: &WorkRoot, project: &Project) -> ColorizerResult<()> {
    let mut pending = colorizer_host::jobs::pages_needing_jobs(project).peekable();
    if pending.peek().is_none() || project.scene_context_rev.is_none() {
        return Ok(());
    }
    let scene = workspace_context(root, project)?;
    for page in pending {
        if Sha256Digest::from_bounded_file(
            root.resolve(&page.canonical_relpath)?,
            Page::MAX_INPUT_BYTES,
        )? != page.canonical_sha256
        {
            return Err(ColorizerError::DigestMismatch("canonical source".into()));
        }
        // A capability plan may precede the first mask build. Preparation
        // requires a mask revision, and reservation always verifies it.
        check_page_inputs(root, &scene, page)?;
    }
    Ok(())
}

fn workspace_context(root: &WorkRoot, project: &Project) -> ColorizerResult<SceneContext> {
    if !path(root, crate::cmd_palette::PALETTE)?.try_exists()? {
        return Err(ColorizerError::MissingArtifact(
            "current locked palette".into(),
        ));
    }
    let style: StyleLock = optional(&path(root, "style-lock.json")?)?
        .ok_or_else(|| ColorizerError::MissingArtifact("current style lock".into()))?;
    style.validate()?;
    if Some(style.revision) != project.style_lock_rev {
        return Err(invalid("style lock is stale"));
    }
    let scene: SceneContext = optional(&path(root, "scene-context.json")?)?
        .ok_or_else(|| ColorizerError::MissingArtifact("current scene context".into()))?;
    if Some(scene.revision) != project.scene_context_rev {
        return Err(invalid("scene context is stale"));
    }
    Ok(scene)
}

fn check_page_inputs(root: &WorkRoot, scene: &SceneContext, page: &Page) -> ColorizerResult<()> {
    scene.lighting_for(&page.page_id)?;
    // Palette sheets omit locations in the request, but still rely on the reviewed regions.
    if page.mask_rev.is_some() {
        crate::cmd_masks::verify_workspace_masks(root, page)
            .map_err(|error| invalid(format!("current masks for {}: {error}", page.page_id)))?;
    }
    Ok(())
}

fn check_workspace_inputs(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    if project.scene_context_rev.is_none() {
        return Ok(());
    }
    let scene = workspace_context(root, project)?;
    let page = project
        .pages
        .iter()
        .find(|page| page.page_id == job.page_id)
        .ok_or_else(|| invalid("job page no longer exists"))?;
    check_page_inputs(root, &scene, page)
}

pub(crate) fn jobs(action: Jobs) -> ColorizerResult<Value> {
    match action {
        Jobs::Prepare {
            project: p,
            capabilities,
            mode,
            target_size,
        } => {
            let target_size = target_size.as_deref().map(parse_target_size).transpose()?;
            let caps = read(&capabilities)?;
            let root = open(&p)?;
            value(colorizer_host::jobs::prepare_workspace_jobs_with_check(
                &root,
                &caps,
                mode.into(),
                target_size,
                |project| check_pending_inputs(&root, project),
            )?)
        }
        Jobs::BeginAttempt {
            project: p,
            job,
            capabilities,
        } => {
            let root = open(&p)?;
            value(colorizer_host::jobs::begin_attempt_with_check(
                &root,
                &job,
                &read(&capabilities)?,
                |project, job| check_workspace_inputs(&root, project, job),
            )?)
        }
        Jobs::Ingest { project: p, result } => {
            let root = open(&p)?;
            value(colorizer_host::ingest_result(&root, &read(&result)?)?)
        }
    }
}

/// Keep parser details and stable codes without echoing an arbitrary workspace filename.
pub(crate) fn job_record_error(id: &str, error: ColorizerError) -> ColorizerError {
    let Some(digest) = id.strip_prefix("job-") else {
        return error;
    };
    if Sha256Digest::new(digest).is_err() {
        return error;
    }
    match error {
        ColorizerError::Validation(reason) => invalid(format!("render job {id}: {reason}")),
        ColorizerError::Conflict(reason) => {
            ColorizerError::Conflict(format!("render job {id}: {reason}"))
        }
        other => other,
    }
}

pub(crate) fn requests(root: &WorkRoot) -> ColorizerResult<Vec<RenderJobRequest>> {
    let mut requests = Vec::new();
    let mut entries = fs::read_dir(path(root, "jobs")?)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if id == "plan" || id.contains('.') {
            continue;
        }
        let request: RenderJobRequest = read(&path(root, format!("jobs/{name}"))?)
            .map_err(|error| job_record_error(id, error))?;
        if id != request.render_job_id {
            return Err(job_record_error(
                id,
                invalid("request filename differs from the recorded job ID"),
            ));
        }
        requests.push(request);
    }
    Ok(requests)
}

pub(crate) fn history(
    root: &WorkRoot,
) -> ColorizerResult<(Vec<RenderJobRequest>, Vec<RenderAttempt>)> {
    let requests = requests(root)?;
    let mut attempts = Vec::new();
    for request in &requests {
        let all: Option<Vec<RenderAttempt>> = optional(&path(
            root,
            format!("jobs/{}.attempts.json", request.render_job_id),
        )?)
        .map_err(|error| job_record_error(&request.render_job_id, error))?;
        if let Some(all) = all {
            attempts.extend(all);
        }
    }
    Ok((requests, attempts))
}
pub(crate) fn recovery(project_path: &Path) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let lock = root.lock()?;
    let p = load_project_unlocked(&root)?;
    let (jobs, attempts) = history(&root)?;
    let mut recovery = colorizer_host::jobs::recover_host_jobs_with_check(
        &root,
        &p,
        &jobs,
        &attempts,
        |project, job| check_workspace_inputs(&root, project, job),
    )?;
    // Losing review evidence must not put a previously approved page back on a
    // host queue. Only an explicit reopen can authorize another attempt.
    let blocked = colorizer_review::review_blockers_with_lock(&p, &root, &lock)?;
    if !blocked.is_empty() {
        recovery
            .accepted_pages
            .retain(|id| !blocked.contains_key(id));
        recovery.unaccepted_pages.extend(blocked.keys().cloned());
        recovery.unaccepted_pages.sort();
    }
    let mut summary = json!({"project": p, "recovery": recovery});
    if !blocked.is_empty() {
        summary["recovery"]["blocked_review_reasons"] = json!(blocked);
    }
    Ok(summary)
}
