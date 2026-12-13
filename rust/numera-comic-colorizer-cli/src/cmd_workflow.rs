use crate::{
    cli::{Batch, Jobs, Mode},
    files::*,
};
use colorizer_ir::*;
use serde::{Deserialize, Serialize};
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

// CLI workspaces need the same local inputs at reservation time as at composition.
// Standalone exchanges can carry a palette and style in memory without a scene.
fn check_workspace_inputs(
    root: &WorkRoot,
    project: &Project,
    job: &RenderJobRequest,
) -> ColorizerResult<()> {
    if project.scene_context_rev.is_none() {
        return Ok(());
    }
    if !path(root, crate::cmd_palette::PALETTE)?.try_exists()? {
        return Err(ColorizerError::MissingArtifact(
            "current locked palette".into(),
        ));
    }
    let style: StyleLock = optional(&path(root, "style-lock.json")?)?
        .ok_or_else(|| ColorizerError::MissingArtifact("current style lock".into()))?;
    style.validate()?;
    if style.revision != job.style_rev {
        return Err(invalid("style lock is stale"));
    }
    let scene: SceneContext = optional(&path(root, "scene-context.json")?)?
        .ok_or_else(|| ColorizerError::MissingArtifact("current scene context".into()))?;
    if scene.revision != job.scene_rev {
        return Err(invalid("scene context is stale"));
    }
    scene.lighting_for(&job.page_id)?;
    if job.expected_role == ArtifactRole::ColorProposal {
        let page = project
            .pages
            .iter()
            .find(|page| page.page_id == job.page_id)
            .ok_or_else(|| invalid("job page no longer exists"))?;
        crate::cmd_masks::load(root, page)
            .map_err(|error| invalid(format!("current masks for {}: {error}", page.page_id)))?;
    }
    Ok(())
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
            value(colorizer_host::jobs::prepare_workspace_jobs(
                &root,
                &caps,
                mode.into(),
                target_size,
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

pub(crate) fn history(
    root: &WorkRoot,
) -> ColorizerResult<(Vec<RenderJobRequest>, Vec<RenderAttempt>)> {
    let mut requests = Vec::new();
    let mut attempts = Vec::new();
    let mut entries = fs::read_dir(path(root, "jobs")?)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.ends_with(".json") || name == "plan.json" || name.matches('.').count() != 1 {
            continue;
        }
        let request: RenderJobRequest = read(&path(root, format!("jobs/{name}"))?)?;
        let all: Option<Vec<RenderAttempt>> = optional(&path(
            root,
            format!("jobs/{}.attempts.json", request.render_job_id),
        )?)?;
        if let Some(all) = all {
            attempts.extend(all);
        }
        requests.push(request);
    }
    Ok((requests, attempts))
}
pub(crate) fn recovery(project_path: &Path) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let _lock = root.lock()?;
    let p = load_project_unlocked(&root)?;
    let (jobs, attempts) = history(&root)?;
    let recovery = colorizer_host::jobs::recover_host_jobs_with_check(
        &root,
        &p,
        &jobs,
        &attempts,
        |project, job| check_workspace_inputs(&root, project, job),
    )?;
    Ok(json!({"project": p, "recovery": recovery}))
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    plan_sha256: Sha256Digest,
    assignment: AssignmentReceipt,
}
#[derive(Serialize, Deserialize)]
struct BoundPlan {
    revision: u64,
    plan: BatchPlan,
    page_digests: Vec<Sha256Digest>,
}
pub(crate) fn batch(action: Batch) -> ColorizerResult<Value> {
    let name = "parallel/plan.json";
    match action {
        Batch::Plan { project: p, shards } => {
            let (root, p) = project(&p)?;
            let plan = BoundPlan {
                revision: p.revision,
                plan: BatchPlan::for_pages(p.pages.len(), shards)?,
                page_digests: p.pages.iter().map(|p| p.canonical_sha256.clone()).collect(),
            };
            crate::files::json(&root, name, &plan)?;
            value(plan)
        }
        Batch::Status { project: p } => {
            let (root, _) = project(&p)?;
            value(optional::<BoundPlan>(&path(&root, name)?)?)
        }
        Batch::Merge { project: p, shards } => {
            let (root, p) = project(&p)?;
            let _lock = root.lock()?;
            let plan_path = path(&root, name)?;
            let plan: BoundPlan = read(&plan_path)?;
            if p.revision != plan.revision
                || !p
                    .pages
                    .iter()
                    .map(|p| &p.canonical_sha256)
                    .eq(&plan.page_digests)
                || shards.is_some_and(|n| n.min(p.pages.len()) != plan.plan.shards.len())
            {
                return Err(invalid("batch plan is stale"));
            }
            let plan_sha256 = Sha256Digest::from_file(&plan_path)?;
            let mut assignments = Vec::new();
            for shard in &plan.plan.shards {
                let receipt: Receipt = read(&path(
                    &root,
                    format!("parallel/shard-{}.receipt.json", shard.index),
                )?)?;
                let end = shard
                    .first_page
                    .checked_add(shard.page_count)
                    .ok_or_else(|| invalid("shard range overflow"))?;
                let expected = p
                    .pages
                    .get(shard.first_page..end)
                    .ok_or_else(|| invalid("shard range outside project"))?;
                if receipt.plan_sha256 != plan_sha256
                    || !receipt
                        .assignment
                        .page_ids
                        .iter()
                        .eq(expected.iter().map(|p| &p.page_id))
                {
                    return Err(invalid("shard receipt does not bind to its assigned pages"));
                }
                assignments.push(receipt.assignment);
            }
            validate_assignments(&p, &assignments, plan.revision, "coordinator")?;
            crate::files::json(&root, "parallel/merged.json", &assignments)?;
            value(assignments)
        }
    }
}
