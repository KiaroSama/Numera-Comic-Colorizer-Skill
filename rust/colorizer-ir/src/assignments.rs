use crate::{ColorizerError, ColorizerResult, DependencyHashes, PageId, Project, StageRole};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const INITIAL_WORKER_CAP: usize = 2;

/// Authority granted at issue time. An unpinned worker can be chosen at handoff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShardAuthority {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    pub role: StageRole,
    pub read_only: bool,
    pub canonical_writer: bool,
}

impl Default for ShardAuthority {
    fn default() -> Self {
        Self {
            worker_id: None,
            role: StageRole::Stage5aAdversarialReviewer,
            read_only: true,
            canonical_writer: false,
        }
    }
}

impl ShardAuthority {
    pub fn permits(&self, row: &AssignmentReceipt) -> bool {
        self.worker_id
            .as_ref()
            .is_none_or(|id| id == &row.worker_id)
            && self.role == row.role
            && self.canonical_writer == row.canonical_writer
            && self.read_only == row.read_only
    }
}

fn valid_role(role: StageRole, read_only: bool, writer: bool) -> bool {
    if read_only {
        !writer
    } else {
        role != StageRole::Stage5aAdversarialReviewer
    }
}

pub fn validate_shard_authorities(
    grants: &[ShardAuthority],
    coordinator_id: &str,
) -> ColorizerResult<()> {
    crate::digest::validate_id(coordinator_id)?;
    let mut workers = BTreeSet::new();
    let mut writer = false;
    for grant in grants {
        if !valid_role(grant.role, grant.read_only, grant.canonical_writer) {
            return Err(ColorizerError::Conflict("invalid shard authority".into()));
        }
        if let Some(id) = grant.worker_id.as_deref() {
            crate::digest::validate_id(id)?;
            if id != coordinator_id {
                workers.insert(id);
            }
        }
        if grant.canonical_writer {
            if writer || grant.worker_id.as_deref() != Some(coordinator_id) {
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
    if assignment.generation == 0
        || assignment.nested
        || assignment.approves_own_work
        || !valid_role(
            assignment.role,
            assignment.read_only,
            assignment.canonical_writer,
        )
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
    let mut grants = Vec::with_capacity(rows.len());
    for row in rows {
        validate_assignment(project, row)?;
        if row.generation != active_generation {
            return Err(ColorizerError::StaleRevision {
                expected: active_generation,
                actual: row.generation,
            });
        }
        grants.push(ShardAuthority {
            worker_id: Some(row.worker_id.clone()),
            role: row.role,
            read_only: row.read_only,
            canonical_writer: row.canonical_writer,
        });
    }
    validate_shard_authorities(&grants, coordinator_id)
}
