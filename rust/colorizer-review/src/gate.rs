use colorizer_ir::{ColorizerResult, Project, PublicationGate, WorkRoot, WorkspaceLock};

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
    project.validate()?;
    let policy = QaPolicy::builtin()?;
    let mut blockers = Vec::new();
    if project.pages.is_empty() {
        blockers.push("project contains no pages".into());
    }
    for page in &project.pages {
        match qa::inspect_page(project, root, page, &policy) {
            Err(error) => blockers.push(format!(
                "{}: QA could not be verified: {error}",
                page.page_id
            )),
            Ok(report) if !report.clears_hard_gates() => {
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
            Ok(_) => (),
        }
    }
    if let Err(error) = ledger::verify_ledger(project, root) {
        blockers.push(format!("visual review is not current: {error}"));
    }
    Ok(PublicationGate {
        allowed: blockers.is_empty(),
        blockers,
    })
}
