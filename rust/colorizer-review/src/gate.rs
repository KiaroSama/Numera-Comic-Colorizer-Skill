use std::collections::BTreeMap;

use colorizer_ir::{
    ColorizerError, ColorizerResult, PageId, Project, PublicationGate, Sha256Digest, WorkRoot,
    WorkspaceLock, cast, load_project_unlocked,
};

use crate::{QaPolicy, ledger, qa};

pub fn publication_gate(project: &Project, root: &WorkRoot) -> ColorizerResult<PublicationGate> {
    let lock = root.lock()?;
    publication_gate_with_lock(project, root, &lock)
}

/// Verify publication while the caller retains exclusive access through delivery.
pub fn publication_gate_with_lock(
    project: &Project,
    root: &WorkRoot,
    lock: &WorkspaceLock,
) -> ColorizerResult<PublicationGate> {
    root.validate_lock(lock)?;
    Ok(assess(project, root)?.0)
}

/// Keeps the same workspace locked from the initial review check through publication.
pub struct PublicationApproval<'a> {
    root: &'a WorkRoot,
    lock: WorkspaceLock,
    project: Project,
    cast: Option<Sha256Digest>,
    evidence: PublicationEvidence,
}

struct PublicationEvidence {
    ledger: Sha256Digest,
    reports: BTreeMap<PageId, Sha256Digest>,
}

impl<'a> PublicationApproval<'a> {
    pub fn acquire(root: &'a WorkRoot, expected: Option<&Project>) -> ColorizerResult<Self> {
        let lock = root.lock()?;
        let project = load_project_unlocked(root)?;
        if expected.is_some_and(|snapshot| snapshot != &project) {
            return Err(ColorizerError::Conflict(
                "export project differs from the committed workspace".into(),
            ));
        }
        let cast = cast::require_approval(root, &project)?;
        let (gate, evidence) = assess(&project, root)?;
        let evidence = evidence.filter(|_| gate.allowed).ok_or_else(|| {
            ColorizerError::Conflict(format!("publication blocked: {}", gate.blockers.join("; ")))
        })?;
        Ok(Self {
            root,
            lock,
            project,
            cast,
            evidence,
        })
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn check_current(&self) -> ColorizerResult<()> {
        self.root.validate_lock(&self.lock)?;
        if load_project_unlocked(self.root)? != self.project
            || cast::require_approval(self.root, &self.project)? != self.cast
            || ledger::verify_with_reports(&self.project, self.root, &self.evidence.reports)?
                .ledger_sha256
                != self.evidence.ledger
        {
            return Err(ColorizerError::Conflict(
                "publication approval changed during export".into(),
            ));
        }
        Ok(())
    }
}

fn assess(
    project: &Project,
    root: &WorkRoot,
) -> ColorizerResult<(PublicationGate, Option<PublicationEvidence>)> {
    project.validate()?;
    let policy = QaPolicy::builtin()?;
    let mut blockers = Vec::new();
    let mut reports = BTreeMap::new();
    if project.pages.is_empty() {
        blockers.push("project contains no pages".into());
    }
    if let Err(error) = cast::require_approval(root, project) {
        blockers.push(format!("human cast approval is not current: {error}"));
    }
    for page in &project.pages {
        match qa::inspect_for_publication(project, root, page, &policy) {
            Err(error) => blockers.push(format!(
                "{}: QA could not be verified: {error}",
                page.page_id
            )),
            Ok((report, _)) if !report.clears_hard_gates() => {
                if report.hard_gate_failures.is_empty() {
                    blockers.push(format!("{}: QA did not pass", page.page_id));
                }
                for defect in report.hard_gate_failures {
                    let code = serde_json::to_value(defect.code)?;
                    blockers.push(format!(
                        "{}: {}: {}",
                        page.page_id,
                        code.as_str().unwrap_or("unknown defect"),
                        defect.message
                    ));
                }
            }
            Ok((_, digest)) => {
                reports.insert(page.page_id.clone(), digest);
            }
        }
    }
    let evidence = match ledger::verify_with_reports(project, root, &reports) {
        Ok(receipt) => Some(PublicationEvidence {
            ledger: receipt.ledger_sha256,
            reports,
        }),
        Err(error) => {
            blockers.push(format!("visual review is not current: {error}"));
            None
        }
    };
    Ok((
        PublicationGate {
            allowed: blockers.is_empty(),
            blockers,
        },
        evidence,
    ))
}
