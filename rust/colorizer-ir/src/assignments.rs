use crate::{ColorizerError, ColorizerResult, DependencyHashes, PageId, Project, StageRole};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const INITIAL_WORKER_CAP: usize = 2;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentReceipt {
    pub project_id: String,
    pub project_revision: u64,
    pub worker_id: String,
    pub generation: u64,
    pub role: StageRole,
    pub canonical_writer: bool,
    pub read_only: bool,
    pub nested: bool,
    #[serde(default)]
    pub approves_own_work: bool,
    #[serde(default)]
    pub page_ids: Vec<PageId>,
    pub dependencies: DependencyHashes,
}

pub fn validate_assignment(
    project: &Project,
    assignment: &AssignmentReceipt,
) -> ColorizerResult<()> {
    crate::digest::validate_id(&assignment.worker_id)?;
    if project.project_id != assignment.project_id {
        return Err(ColorizerError::Conflict(
            "assignment belongs to another project".into(),
        ));
    }
    if project.revision != assignment.project_revision {
        return Err(ColorizerError::StaleRevision {
            expected: project.revision,
            actual: assignment.project_revision,
        });
    }
    let can_write = assignment.role != StageRole::Stage5aAdversarialReviewer;
    if assignment.generation == 0
        || assignment.nested
        || assignment.approves_own_work
        || (!can_write && !assignment.read_only)
        || assignment.read_only && assignment.canonical_writer
        || assignment.dependencies.is_empty()
    {
        return Err(ColorizerError::Conflict(
            "invalid assignment authority or missing dependency bindings".into(),
        ));
    }
    let pages: BTreeSet<_> = project.pages.iter().map(|p| &p.page_id).collect();
    let mut seen = BTreeSet::new();
    if assignment
        .page_ids
        .iter()
        .any(|p| !pages.contains(p) || !seen.insert(p))
    {
        return Err(ColorizerError::Validation(
            "unknown or duplicate assignment page".into(),
        ));
    }
    Ok(())
}

pub fn validate_assignments(
    project: &Project,
    rows: &[AssignmentReceipt],
    active_generation: u64,
    coordinator_id: &str,
) -> ColorizerResult<()> {
    crate::digest::validate_id(coordinator_id)?;
    let mut workers = BTreeSet::new();
    let mut writer = false;
    for row in rows {
        validate_assignment(project, row)?;
        if row.generation != active_generation {
            return Err(ColorizerError::StaleRevision {
                expected: active_generation,
                actual: row.generation,
            });
        }
        if row.worker_id != coordinator_id {
            workers.insert(&row.worker_id);
        }
        if row.canonical_writer {
            if writer || row.worker_id != coordinator_id {
                return Err(ColorizerError::Conflict(
                    "only the coordinator can hold the single canonical writer assignment".into(),
                ));
            }
            writer = true;
        }
    }
    if workers.len() > INITIAL_WORKER_CAP {
        return Err(ColorizerError::BudgetExhausted("initial worker cap".into()));
    }
    Ok(())
}
