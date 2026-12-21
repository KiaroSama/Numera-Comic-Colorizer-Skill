use crate::{cli::Batch, files::*};
use colorizer_ir::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::ErrorKind, path::Path};

const PLAN: &str = "parallel/plan.json";
const MERGED: &str = "parallel/merged.json";
const GENERATION: &str = "batch-generation.json";
const COORDINATOR: &str = "coordinator";
const REPLAN: &str = "batch plan is stale or incomplete. Run batch plan and collect fresh receipts";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Adoption {
    plan_sha256: Sha256Digest,
    outputs: Vec<AcceptedOutput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptedOutput {
    page_id: PageId,
    worker_id: String,
    rendered_sha256: Sha256Digest,
}

// A merged assignment grants authority. Only an explicit handoff of matching bytes
// makes the assigned worker a contributor to the new render.
pub(crate) fn accepted_outputs(
    root: &WorkRoot,
    project: &Project,
    receipt: Option<&Path>,
) -> ColorizerResult<std::collections::BTreeMap<PageId, (String, Sha256Digest)>> {
    let mut accepted = std::collections::BTreeMap::new();
    let Some(file) = receipt else {
        return Ok(accepted);
    };
    let adoption: Adoption = read(file)?;
    let issued: IssuedPlan = read(&path(root, GENERATION)?)?;
    let plan_bytes = read_json_bytes(&path(root, PLAN)?)?;
    let merged = read_json_bytes(&path(root, MERGED)?)?;
    if adoption.outputs.is_empty()
        || issued.plan_sha256 != adoption.plan_sha256
        || issued.plan_sha256 != Sha256Digest::from_bytes(&plan_bytes)
        || issued.merged_sha256 != Some(Sha256Digest::from_bytes(&merged))
    {
        return Err(invalid(REPLAN));
    }
    let plan: BoundPlan = serde_json::from_slice(&plan_bytes)?;
    let rows: Vec<AssignmentReceipt> = serde_json::from_slice(&merged)?;
    validate_assignments(project, &rows, issued.generation, COORDINATOR)?;
    let count = rows.len();
    if plan.generation != issued.generation
        || plan.project_id != project.project_id
        || plan.revision != project.revision
        || plan.assignments.len() != count
        || plan.plan.shards != BatchPlan::for_pages(project.pages.len(), Some(count))?.shards
        || plan.shard_dependencies != dependencies(root, project, &plan.plan)?
    {
        return Err(invalid(REPLAN));
    }
    let mut workers = std::collections::BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let shard = &plan.plan.shards[i];
        let pages = &project.pages[shard.first_page..shard.first_page + shard.page_count];
        if !plan.assignments[i].permits(row)
            || row.dependencies != plan.shard_dependencies[i]
            || !row
                .page_ids
                .iter()
                .eq(pages.iter().map(|page| &page.page_id))
        {
            return Err(invalid(REPLAN));
        }
        if !row.read_only
            && !row.canonical_writer
            && row.worker_id != COORDINATOR
            && matches!(
                row.role,
                StageRole::Stage4ColorApplication | StageRole::Stage5bDefectRepair
            )
        {
            workers.extend(row.page_ids.iter().map(|id| (id, &row.worker_id)));
        }
    }
    for output in adoption.outputs {
        if workers.get(&output.page_id).copied() != Some(&output.worker_id)
            || accepted
                .insert(output.page_id, (output.worker_id, output.rendered_sha256))
                .is_some()
        {
            return Err(invalid("duplicate page or unauthorized render contributor"));
        }
    }
    Ok(accepted)
}

#[derive(Deserialize)]
struct Receipt {
    plan_sha256: Sha256Digest,
    assignment: AssignmentReceipt,
}

#[derive(Serialize, Deserialize)]
struct BoundPlan {
    project_id: String,
    revision: u64,
    generation: u64,
    plan: BatchPlan,
    page_digests: Vec<Sha256Digest>,
    shard_dependencies: Vec<DependencyHashes>,
    assignments: Vec<ShardAuthority>,
}

#[derive(Serialize, Deserialize)]
struct IssuedPlan {
    generation: u64,
    plan_sha256: Sha256Digest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merged_sha256: Option<Sha256Digest>,
}

pub(crate) fn batch(action: Batch) -> ColorizerResult<Value> {
    let project_path = match &action {
        Batch::Plan { project, .. } | Batch::Status { project } | Batch::Merge { project, .. } => {
            project
        }
    };
    let root = open(project_path)?;
    let lock = root.lock()?;
    let project = load_project_unlocked(&root)?;
    let saved = path(&root, PLAN)?;
    match action {
        Batch::Plan {
            shards,
            assignments,
            ..
        } => {
            let plan = BatchPlan::for_pages(project.pages.len(), shards)?;
            let assignments: Vec<ShardAuthority> = match assignments {
                Some(file) => read(&file)?,
                None => vec![ShardAuthority::default(); plan.shards.len()],
            };
            if assignments.len() != plan.shards.len() {
                return Err(invalid(
                    "provide one assignment per planned shard in source order",
                ));
            }
            validate_shard_authorities(&assignments, COORDINATOR)?;
            let snapshot = BoundPlan {
                generation: next_generation(&root, &saved)?,
                project_id: project.project_id.clone(),
                revision: project.revision,
                page_digests: project
                    .pages
                    .iter()
                    .map(|p| p.canonical_sha256.clone())
                    .collect(),
                shard_dependencies: dependencies(&root, &project, &plan)?,
                assignments,
                plan,
            };
            // The coordinator's record survives restoration of an old parallel directory.
            let encoded = bounded_json_bytes(&snapshot)?;
            let issued = IssuedPlan {
                generation: snapshot.generation,
                plan_sha256: Sha256Digest::from_bytes(&encoded),
                merged_sha256: None,
            };
            let paths = [
                RelativeWorkPath::new(PLAN)?,
                RelativeWorkPath::new(GENERATION)?,
            ];
            with_artifact_transaction(&root, &lock, &paths, || {
                bytes(&saved, &encoded)?;
                json(&root, GENERATION, &issued)
            })?;
            value(snapshot)
        }
        // Pre-generation plans remain inspectable, but cannot prove freshness.
        Batch::Status { .. } => value(optional::<Value>(&saved)?),
        Batch::Merge { shards, .. } => {
            merge(&root, &lock, &project, &read_json_bytes(&saved)?, shards)
        }
    }
}

fn next_generation(root: &WorkRoot, saved: &Path) -> ColorizerResult<u64> {
    // Microseconds fit exactly in JSON clients using IEEE-754 numbers. A
    // monotonic floor handles coarse clocks and backwards clock corrections.
    let now = u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1000)
        .map_err(|_| invalid("batch clock precedes the Unix epoch"))?;
    let prior = |file: &Path| -> ColorizerResult<u64> {
        match read_json_bytes(file) {
            Ok(bytes) => Ok(serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v["generation"].as_u64())
                .filter(|n| *n < (1 << 53) - 1)
                .unwrap_or_default()),
            Err(ColorizerError::Io(err)) if err.kind() == ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error),
        }
    };
    Ok(now.max(prior(&path(root, GENERATION)?)?.max(prior(saved)?) + 1))
}

fn merge(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    plan_bytes: &[u8],
    shards: Option<usize>,
) -> ColorizerResult<Value> {
    let snapshot: BoundPlan = serde_json::from_slice(plan_bytes).map_err(|_| invalid(REPLAN))?;
    let count = snapshot.plan.shards.len();
    let plan_sha256 = Sha256Digest::from_bytes(plan_bytes);
    let mut issued: IssuedPlan = match optional(&path(root, GENERATION)?) {
        Ok(Some(issued)) => issued,
        Ok(None) | Err(ColorizerError::Validation(_)) => return Err(invalid(REPLAN)),
        Err(error) => return Err(error),
    };
    if snapshot.project_id != project.project_id
        || snapshot.revision != project.revision
        || snapshot.generation == 0
        || issued.generation != snapshot.generation
        || issued.plan_sha256 != plan_sha256
        || snapshot.assignments.len() != count
        || count == 0
        || !project
            .pages
            .iter()
            .map(|p| &p.canonical_sha256)
            .eq(&snapshot.page_digests)
        || snapshot.plan.shards
            != BatchPlan::for_pages(project.pages.len(), Some(shards.unwrap_or(count)))?.shards
        || snapshot.shard_dependencies != dependencies(root, project, &snapshot.plan)?
    {
        return Err(invalid(REPLAN));
    }

    let mut assignments = Vec::with_capacity(count);
    // Exact agreement with for_pages above guarantees all indexes and ranges.
    for shard in &snapshot.plan.shards {
        let receipt: Receipt = read(&path(
            root,
            format!("parallel/shard-{}.receipt.json", shard.index),
        )?)?;
        let expected = &project.pages[shard.first_page..shard.first_page + shard.page_count];
        if receipt.plan_sha256 != plan_sha256
            || !snapshot.assignments[shard.index].permits(&receipt.assignment)
            || receipt.assignment.dependencies != snapshot.shard_dependencies[shard.index]
            || !receipt
                .assignment
                .page_ids
                .iter()
                .eq(expected.iter().map(|p| &p.page_id))
        {
            return Err(invalid(
                "shard receipt does not match its plan, authority, pages or dependencies",
            ));
        }
        assignments.push(receipt.assignment);
    }
    validate_assignments(project, &assignments, snapshot.generation, COORDINATOR)?;
    let encoded = bounded_json_bytes(&assignments)?;
    let digest = Sha256Digest::from_bytes(&encoded);
    if let Some(previous) = &issued.merged_sha256 {
        if previous != &digest {
            return Err(ColorizerError::Conflict(
                "this generation is complete. Issue a new plan before changing assignments".into(),
            ));
        }
        // A retry can restore a lost copy only from the exact accepted set.
        if path(root, MERGED)?.try_exists()? {
            if Sha256Digest::from_file(path(root, MERGED)?)? != digest {
                return Err(ColorizerError::DigestMismatch(MERGED.into()));
            }
            return value(assignments);
        }
    }
    issued.merged_sha256 = Some(digest);
    let paths = [
        RelativeWorkPath::new(MERGED)?,
        RelativeWorkPath::new(GENERATION)?,
    ];
    with_artifact_transaction(root, lock, &paths, || {
        bytes(root.resolve(&paths[0])?.as_path(), &encoded)?;
        json(root, GENERATION, &issued)
    })?;
    value(assignments)
}

fn dependencies(
    root: &WorkRoot,
    project: &Project,
    plan: &BatchPlan,
) -> ColorizerResult<Vec<DependencyHashes>> {
    let bank: ReferenceBankFile =
        optional(&path(root, "references/bank.json")?)?.unwrap_or_default();
    if project.color_bible_rev.is_some() {
        let bible: ColorBible = read(&path(root, crate::cmd_palette::PALETTE)?)?;
        bible.validate_locked_revision(project.color_bible_rev)?;
        validate_palette_evidence(project, &bible, &bank)?;
        if let Some(cast) = colorizer_ir::cast::approved_cast(root, project)? {
            cast.validate_palette(&bible)?;
        }
    }
    // A worker may also use an approved sheet that no swatch cites yet.
    crate::cmd_palette::verify_reference_records(
        root,
        bank.records
            .iter()
            .filter(|record| record.status == ReviewStatus::Approved),
    )?;
    if let Some(rev) = project.style_lock_rev {
        let style: StyleLock = read(&path(root, "style-lock.json")?)?;
        style.validate()?;
        if style.revision != rev {
            return Err(invalid("stale batch style"));
        }
    }
    if let Some(rev) = project.scene_context_rev {
        let scene: SceneContext = read(&path(root, "scene-context.json")?)?;
        if scene.revision != rev {
            return Err(invalid("stale batch scene"));
        }
        if let Some(page) = project.pages.first() {
            scene.lighting_for(&page.page_id)?;
        }
    }
    let mut context = DependencyHashes::new();
    let status = cast::status(root, project)?;
    if status.status != "legacy" {
        context.insert(
            "cast-approval".to_owned(),
            Sha256Digest::from_bytes(&serde_json::to_vec(&status)?),
        );
    }
    for name in [
        "project.json",
        "color-bible.json",
        "style-lock.json",
        "scene-context.json",
        "palette-dependencies.json",
        "references/bank.json",
    ] {
        match Sha256Digest::from_file(path(root, name)?) {
            Ok(hash) => {
                context.insert(name.to_string(), hash);
            }
            Err(ColorizerError::Io(err))
                if err.kind() == ErrorKind::NotFound && name != "project.json" => {}
            Err(err) => return Err(err),
        }
    }
    let shared = Sha256Digest::from_bytes(&serde_json::to_vec(&context)?);
    let mut result = Vec::with_capacity(plan.shards.len());
    for shard in &plan.shards {
        let mut deps = DependencyHashes::new();
        deps.insert("context".to_owned(), shared.clone());
        for page in &project.pages[shard.first_page..shard.first_page + shard.page_count] {
            deps.insert(
                format!("page/{}", page.page_id),
                page_digest(root, project, page)?,
            );
        }
        result.push(deps);
    }
    Ok(result)
}

fn page_digest(root: &WorkRoot, project: &Project, page: &Page) -> ColorizerResult<Sha256Digest> {
    let id = &page.page_id;
    let mut inputs = DependencyHashes::new();
    let mut add = |name: &str| -> ColorizerResult<()> {
        inputs.insert(name.to_owned(), Sha256Digest::from_file(path(root, name)?)?);
        Ok(())
    };
    // load_project_unlocked verified each distinct original once under this
    // lock. Reuse its digest below even when many pages share a single PDF.
    if Sha256Digest::from_bounded_file(
        root.resolve(&page.canonical_relpath)?,
        Page::MAX_INPUT_BYTES,
    )? != page.canonical_sha256
    {
        return Err(ColorizerError::DigestMismatch(
            page.canonical_relpath.to_string(),
        ));
    }
    if page.mask_rev.is_some() {
        let name = format!("masks/{id}.json");
        add(&name)?;
        if page.rendered_rev.is_none() {
            crate::cmd_masks::verify_workspace_masks(root, page)?;
        }
        add(&format!("masks/{id}.regions.json"))?;
        add(&format!("regions/{id}.json"))?;
    }
    if let Some(rev) = page.layer_rev {
        let name = format!("layers/{id}.json");
        add(&name)?;
        if page.rendered_rev.is_none() {
            let layer: ColorLayer = read(&path(root, &name)?)?;
            if layer.page_id != *id
                || layer.revision != rev
                || layer.source_sha256 != page.canonical_sha256
                || layer.layer_sha256 != colorizer_review::layer_digest(root, &layer)?
            {
                return Err(invalid("stale batch color layer"));
            }
        }
    }
    if page.rendered_rev.is_some() {
        // Verify masks, layer payloads, candidate and rendered bytes against their receipts.
        let evidence = crate::cmd_masks::verify_render_inputs(project, root, page)?;
        add(&format!("rendered/{id}.evidence.json"))?;
        inputs.insert(
            evidence.rendered_relpath.to_string(),
            evidence.rendered_sha256,
        );
    }
    inputs.insert(
        page.canonical_relpath.to_string(),
        page.canonical_sha256.clone(),
    );
    inputs.insert(
        page.original_relpath.to_string(),
        page.original_sha256.clone(),
    );
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&inputs)?))
}
