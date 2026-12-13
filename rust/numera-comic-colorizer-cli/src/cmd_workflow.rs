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
            value(colorizer_host::begin_attempt(
                &root,
                &job,
                &read(&capabilities)?,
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
    Ok(
        json!({"project":p,"recovery":colorizer_host::jobs::recover_host_jobs(&root,&p,&jobs,&attempts)?}),
    )
}
