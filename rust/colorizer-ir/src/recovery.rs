use crate::{
    ColorizerError, ColorizerResult, JobState, PageId, Project, RenderAttempt, RenderJobRequest,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AttemptRef {
    pub render_job_id: String,
    pub attempt_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecoveryPlan {
    #[serde(default)]
    pub accepted_pages: Vec<PageId>,
    #[serde(default)]
    pub unaccepted_pages: Vec<PageId>,
    /// Legacy unqualified IDs. Use `reconcile_attempts` to address attempts.
    #[serde(default)]
    pub reconcile_attempt_ids: Vec<String>,
    #[serde(default)]
    pub reconcile_attempts: Vec<AttemptRef>,
    #[serde(default)]
    pub ready_job_ids: Vec<String>,
    #[serde(default)]
    pub blocked_job_ids: Vec<String>,
    /// Local reasons a prepared request cannot start a fresh attempt.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blocked_job_reasons: BTreeMap<String, String>,
}

pub fn reconcile_recovery(
    project: &Project,
    requests: &[RenderJobRequest],
    attempts: &[RenderAttempt],
) -> ColorizerResult<RecoveryPlan> {
    reconcile_recovery_with(project, requests, attempts, |_| Ok(()))
}

/// Check fresh submissions only after classifying completed work and live attempts.
pub fn reconcile_recovery_with(
    project: &Project,
    requests: &[RenderJobRequest],
    attempts: &[RenderAttempt],
    mut check_ready: impl FnMut(&RenderJobRequest) -> ColorizerResult<()>,
) -> ColorizerResult<RecoveryPlan> {
    let pages: BTreeSet<_> = project.pages.iter().map(|p| &p.page_id).collect();
    let accepted: BTreeSet<_> = project
        .pages
        .iter()
        .filter(|p| p.rendered_rev.is_some() && p.review_rev == p.rendered_rev)
        .map(|p| &p.page_id)
        .collect();
    let mut plan = RecoveryPlan {
        accepted_pages: accepted.iter().map(|p| (*p).clone()).collect(),
        unaccepted_pages: pages.difference(&accepted).map(|p| (*p).clone()).collect(),
        reconcile_attempt_ids: Vec::new(),
        reconcile_attempts: Vec::new(),
        ready_job_ids: Vec::new(),
        blocked_job_ids: Vec::new(),
        blocked_job_reasons: BTreeMap::new(),
    };
    let mut jobs = BTreeMap::new();
    for req in requests {
        req.validate()?;
        if !pages.contains(&req.page_id) || jobs.insert(&req.render_job_id, Vec::new()).is_some() {
            return Err(ColorizerError::Validation(
                "unknown request page or duplicate job ID".into(),
            ));
        }
    }
    let mut ids = BTreeSet::new();
    for attempt in attempts {
        if !ids.insert((&attempt.render_job_id, &attempt.attempt_id)) {
            return Err(ColorizerError::DuplicateKey(format!(
                "{}/{}",
                attempt.render_job_id, attempt.attempt_id
            )));
        }
        jobs.get_mut(&attempt.render_job_id)
            .ok_or_else(|| ColorizerError::Validation("attempt references an unknown job".into()))?
            .push(attempt);
    }
    for request in requests {
        let history = &jobs[&request.render_job_id];
        let page_reviewed = accepted.contains(&request.page_id);
        if history.iter().any(|p| p.state == JobState::Accepted) {
            continue;
        }
        let mut resumable = false;
        for attempt in history {
            if !attempt.state.is_closed_unaccepted()
                && (!page_reviewed || attempt.state.awaits_host_result())
            {
                plan.reconcile_attempt_ids.push(attempt.attempt_id.clone());
                plan.reconcile_attempts.push(AttemptRef {
                    render_job_id: attempt.render_job_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                });
                resumable = true;
            }
        }
        if page_reviewed || resumable {
            continue;
        }
        let used = u32::try_from(history.len())
            .map_err(|_| ColorizerError::BudgetExhausted("image attempts".into()))?;
        let readiness = if used >= request.attempt_budget {
            Err(ColorizerError::BudgetExhausted("image attempts".into()))
        } else {
            check_ready(request)
        };
        match readiness {
            Ok(()) => plan.ready_job_ids.push(request.render_job_id.clone()),
            Err(error) => {
                plan.blocked_job_ids.push(request.render_job_id.clone());
                plan.blocked_job_reasons
                    .insert(request.render_job_id.clone(), error.to_string());
            }
        }
    }
    Ok(plan)
}
