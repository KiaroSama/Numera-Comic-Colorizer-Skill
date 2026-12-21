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
    let mut digests = crate::evidence::SourceDigests::default();
    for page in &project.pages {
        match qa::inspect_for_publication(project, root, page, &policy, &mut digests) {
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
    let evidence = match ledger::verify_with_reports_in_pass(project, root, &reports, &mut digests)
    {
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

#[cfg(test)]
mod tests {
    use super::*;
    use colorizer_ir::{Page, PageClassification, RelativeWorkPath};
    use std::fs;

    #[test]
    fn reg_pdf_hash_reuses_only_original_in_each_pass() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let _lock = root.lock().unwrap();
        let original = RelativeWorkPath::new("originals/book.pdf").unwrap();
        let path = root.resolve(&original).unwrap();
        fs::write(&path, b"source bytes").unwrap();
        let mut page = Page {
            page_id: PageId::new("p1").unwrap(),
            source_order: 0,
            display_name: "page one".into(),
            original_relpath: original,
            original_sha256: Sha256Digest::from_bytes(b"source bytes"),
            canonical_relpath: RelativeWorkPath::new("source/p1.png").unwrap(),
            canonical_sha256: Sha256Digest::from_bytes(b"first raster"),
            width: 1,
            height: 1,
            bit_depth: 8,
            has_alpha: false,
            exif_orientation: None,
            icc_policy: "srgb".into(),
            pdf_transform: None,
            is_spread: false,
            classification: PageClassification::Colored,
            color_pixel_ratio: 1.,
            mask_rev: None,
            layer_rev: None,
            rendered_rev: None,
            review_rev: None,
        };
        fs::write(
            root.resolve(&page.canonical_relpath).unwrap(),
            b"first raster",
        )
        .unwrap();
        let mut digests = crate::evidence::SourceDigests::default();
        digests.verify(&root, &page).unwrap();
        page.page_id = PageId::new("p2").unwrap();
        page.canonical_relpath = RelativeWorkPath::new("source/p2.png").unwrap();
        page.canonical_sha256 = Sha256Digest::from_bytes(b"second raster");
        fs::write(
            root.resolve(&page.canonical_relpath).unwrap(),
            b"second raster",
        )
        .unwrap();
        digests.verify(&root, &page).unwrap();
        assert_eq!(digests.original_reads, 1);
        assert_eq!(digests.canonical_reads, 2);
        let mut wrong = page.clone();
        wrong.original_sha256 = Sha256Digest::from_bytes(b"wrong");
        assert!(digests.verify(&root, &wrong).is_err());
        fs::write(path, b"changed").unwrap();
        assert!(
            crate::evidence::SourceDigests::default()
                .verify(&root, &page)
                .is_err()
        );
    }
}
