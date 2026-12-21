use std::collections::BTreeMap;

use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageId, Project, ReviewEntry, ReviewLedger, ReviewMode,
    ReviewReceipt, ReviewVerdict, Sha256Digest, StageRole, WorkRoot, WorkspaceLock,
};

use crate::{
    evidence::{Current, valid_worker},
    files::{self, invalid, path, timestamp},
    pack::{ReviewPack, current_pack},
    qa,
};

const LEDGER: &str = "review/ledger.json";

pub fn load_ledger(root: &WorkRoot) -> ColorizerResult<ReviewLedger> {
    files::json(&path(root, LEDGER)?)
}

pub fn record_review(root: &WorkRoot, ledger: &ReviewLedger) -> ColorizerResult<()> {
    let lock = root.lock()?;
    record_review_with_lock(root, ledger, &lock)
}

/// Replace the ledger while retaining the caller's workspace transaction lock.
pub fn record_review_with_lock(
    root: &WorkRoot,
    ledger: &ReviewLedger,
    lock: &WorkspaceLock,
) -> ColorizerResult<()> {
    root.validate_lock(lock)?;
    if ledger.schema_version != 1 || !valid_worker(&ledger.run_id) {
        return Err(invalid("invalid review ledger identity"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for entry in &ledger.entries {
        validate_identity(entry, &ledger.run_id)?;
        if !seen.insert((
            &entry.page_id,
            &entry.item_id,
            entry.stage,
            entry.artifact_rev,
        )) {
            return Err(ColorizerError::DuplicateKey(entry.item_id.clone()));
        }
    }
    files::atomic_json(&path(root, LEDGER)?, ledger)
}

pub struct ReviewPass<'a> {
    pub run_id: &'a str,
    pub item_id: &'a str,
    pub mode: ReviewMode,
    pub worker_id: Option<&'a str>,
}

/// Captures the current binding for an item the reviewer has inspected.
pub fn review_entry(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
    pass: &ReviewPass<'_>,
) -> ColorizerResult<ReviewEntry> {
    let _lock = root.lock()?;
    let page = files::page(project, page_id)?;
    let (current, pack) = evidence(
        project,
        root,
        page,
        None,
        &mut crate::evidence::SourceDigests::default(),
    )?;
    if !pack.items.iter().any(|item| item.item_id == pass.item_id) {
        return Err(ColorizerError::Conflict(format!(
            "unknown review item {}",
            pass.item_id
        )));
    }
    let mut entry = entry_for(page, &current, &pack, pass.run_id, pass.item_id)?;
    entry.review_mode = pass.mode;
    entry.worker_id = pass.worker_id.map(str::to_owned);
    entry.recorded_utc = files::now()?;
    validate_pass(&entry, pass.run_id, &current)?;
    Ok(entry)
}

pub fn review_receipt(project: &Project, root: &WorkRoot) -> ColorizerResult<ReviewReceipt> {
    let lock = root.lock()?;
    review_receipt_with_lock(project, root, &lock)
}

/// Validate the ledger without releasing the surrounding workspace transaction.
pub fn review_receipt_with_lock(
    project: &Project,
    root: &WorkRoot,
    lock: &WorkspaceLock,
) -> ColorizerResult<ReviewReceipt> {
    root.validate_lock(lock)?;
    verify_ledger(project, root)
}

pub fn verify_review(
    project: &Project,
    root: &WorkRoot,
    receipt: &ReviewReceipt,
) -> ColorizerResult<()> {
    let _lock = root.lock()?;
    let actual = verify_ledger(project, root)?;
    let verified = timestamp(&receipt.verified_utc)?;
    if receipt.schema_version != actual.schema_version
        || receipt.run_id != actual.run_id
        || receipt.ledger_sha256 != actual.ledger_sha256
        || receipt.entries != actual.entries
        || verified > time::OffsetDateTime::now_utc()
        || receipt
            .entries
            .iter()
            .any(|row| timestamp(&row.recorded_utc).is_ok_and(|t| t > verified))
    {
        return Err(ColorizerError::DigestMismatch("review receipt".into()));
    }
    Ok(())
}

fn verify_ledger(project: &Project, root: &WorkRoot) -> ColorizerResult<ReviewReceipt> {
    verify_with_reports(project, root, &BTreeMap::new())
}

pub(crate) fn verify_with_reports(
    project: &Project,
    root: &WorkRoot,
    reports: &BTreeMap<PageId, Sha256Digest>,
) -> ColorizerResult<ReviewReceipt> {
    verify_with_reports_in_pass(
        project,
        root,
        reports,
        &mut crate::evidence::SourceDigests::default(),
    )
}

pub(crate) fn verify_with_reports_in_pass(
    project: &Project,
    root: &WorkRoot,
    reports: &BTreeMap<PageId, Sha256Digest>,
    digests: &mut crate::evidence::SourceDigests,
) -> ColorizerResult<ReviewReceipt> {
    project.validate()?;
    let ledger = load_ledger(root)?;
    let expected = expected_for_ledger(project, root, &ledger, reports, digests)?;
    ledger.verify(&expected)
}

fn expected_for_ledger(
    project: &Project,
    root: &WorkRoot,
    ledger: &ReviewLedger,
    reports: &BTreeMap<PageId, Sha256Digest>,
    digests: &mut crate::evidence::SourceDigests,
) -> ColorizerResult<Vec<ReviewEntry>> {
    let mut expected = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for row in &ledger.entries {
        validate_identity(row, &ledger.run_id)?;
        if !seen.insert((&row.page_id, &row.item_id, row.stage, row.artifact_rev)) {
            return Err(ColorizerError::DuplicateKey(row.item_id.clone()));
        }
        files::page(project, &row.page_id)?;
    }
    for page in &project.pages {
        expected.extend(expected_for_page(
            project,
            root,
            page,
            ledger,
            reports.get(&page.page_id),
            digests,
        )?);
    }
    Ok(expected)
}

/// Validate a complete submission even when its reviewer explicitly rejects an item.
pub fn validate_review_submission_with_lock(
    project: &Project,
    root: &WorkRoot,
    ledger: &ReviewLedger,
    lock: &WorkspaceLock,
) -> ColorizerResult<()> {
    root.validate_lock(lock)?;
    project.validate()?;
    let expected = expected_for_ledger(
        project,
        root,
        ledger,
        &BTreeMap::new(),
        &mut crate::evidence::SourceDigests::default(),
    )?;
    ledger.validate_bindings(&expected)
}

/// Return visual defects only from the current page and its complete, verified review.
pub fn current_visual_findings_with_lock(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    report: &colorizer_ir::QaReport,
    lock: &WorkspaceLock,
) -> ColorizerResult<Vec<colorizer_ir::DefectFinding>> {
    root.validate_lock(lock)?;
    let ledger = match load_ledger(root) {
        Ok(ledger) => ledger,
        Err(ColorizerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let entries: Vec<_> = ledger
        .entries
        .into_iter()
        .filter(|row| row.page_id == page.page_id)
        .collect();
    if entries.iter().all(|row| row.defects.is_empty())
        || entries.iter().any(|row| {
            Some(row.artifact_rev) != page.review_artifact_revision()
                || row.rendered_sha256 != report.rendered_sha256
                || row.source_sha256 != report.source_sha256
        })
    {
        return Ok(Vec::new());
    }
    let local = ReviewLedger { entries, ..ledger };
    let expected = match expected_for_page(
        project,
        root,
        page,
        &local,
        None,
        &mut crate::evidence::SourceDigests::default(),
    ) {
        Ok(expected) => expected,
        Err(ColorizerError::DigestMismatch(_) | ColorizerError::MissingArtifact(_)) => {
            return Ok(Vec::new());
        }
        Err(ColorizerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    if local.entries.iter().any(|row| {
        !expected
            .iter()
            .any(|item| row.review_pack_sha256 == item.review_pack_sha256)
    }) {
        return Ok(Vec::new());
    }
    if let Err(error) = local.validate_bindings(&expected) {
        return match error {
            ColorizerError::DigestMismatch(_) => Ok(Vec::new()),
            other => Err(other),
        };
    }
    Ok(local
        .entries
        .into_iter()
        .flat_map(|entry| entry.defects)
        .collect())
}

fn expected_for_page(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    ledger: &ReviewLedger,
    inspected: Option<&Sha256Digest>,
    digests: &mut crate::evidence::SourceDigests,
) -> ColorizerResult<Vec<ReviewEntry>> {
    let (current, pack) = evidence(project, root, page, inspected, digests)?;
    for entry in ledger
        .entries
        .iter()
        .filter(|entry| entry.page_id == page.page_id)
    {
        validate_pass(entry, &ledger.run_id, &current)?;
        for finding in &entry.defects {
            if finding.page_id != page.page_id
                || finding.region_id.as_ref().is_some_and(|id| {
                    !current.edit.as_ref().is_some_and(|edit| {
                        edit.regions
                            .regions
                            .iter()
                            .any(|region| region.label.to_string() == id.as_str())
                    })
                })
            {
                return Err(invalid(
                    "review finding is not bound to a current page region",
                ));
            }
        }
    }
    pack.items
        .iter()
        .map(|item| entry_for(page, &current, &pack, &ledger.run_id, &item.item_id))
        .collect()
}

/// Check marked pages independently so a stale page cannot hide valid progress elsewhere.
/// This read-only view never reopens a page or authorizes publication.
pub fn review_blockers_with_lock(
    project: &Project,
    root: &WorkRoot,
    lock: &WorkspaceLock,
) -> ColorizerResult<BTreeMap<PageId, String>> {
    root.validate_lock(lock)?;
    let mut marked = project
        .pages
        .iter()
        .filter(|p| p.has_current_review())
        .peekable();
    if marked.peek().is_none() {
        return Ok(BTreeMap::new());
    }
    let Ok(ledger) = load_ledger(root) else {
        return Ok(marked.map(|page| (
            page.page_id.clone(),
            "Review ledger missing or unreadable. Restore review/ledger.json and run qa verify-review.".into(),
        )).collect());
    };
    let mut by_page = BTreeMap::<PageId, Vec<ReviewEntry>>::new();
    for entry in ledger.entries {
        by_page
            .entry(entry.page_id.clone())
            .or_default()
            .push(entry);
    }
    let mut blocked = BTreeMap::new();
    let mut digests = crate::evidence::SourceDigests::default();
    for page in marked {
        let local = ReviewLedger {
            schema_version: ledger.schema_version,
            run_id: ledger.run_id.clone(),
            entries: by_page.remove(&page.page_id).unwrap_or_default(),
        };
        if let Err(error) = expected_for_page(project, root, page, &local, None, &mut digests)
            .and_then(|expected| local.verify(&expected))
        {
            blocked.insert(
                page.page_id.clone(),
                format!("{error}. Restore the reviewed files and run qa verify-review."),
            );
        }
    }
    Ok(blocked)
}

fn evidence(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    inspected: Option<&Sha256Digest>,
    digests: &mut crate::evidence::SourceDigests,
) -> ColorizerResult<(Current, ReviewPack)> {
    let (qa, policy, current) = qa::review_report_in_pass(project, root, page, inspected, digests)?;
    let pack = current_pack(root, page, &current, &qa, policy.as_ref())?;
    Ok((current, pack))
}

fn entry_for(
    page: &Page,
    current: &Current,
    pack: &ReviewPack,
    run_id: &str,
    item_id: &str,
) -> ColorizerResult<ReviewEntry> {
    let (mask, region, context, layer) = if let Some(edit) = &current.edit {
        let author = current
            .author
            .as_ref()
            .ok_or_else(|| invalid("missing render author"))?;
        let author_sha = Sha256Digest::from_bytes(&serde_json::to_vec(author)?);
        let context = files::ordered_digest(&[
            edit.palette_sha256.clone(),
            edit.style_sha256.clone(),
            edit.scene_sha256.clone(),
            author_sha,
        ])?;
        (
            edit.mask_sha256.clone(),
            edit.region_map_sha256.clone(),
            context,
            edit.layer_sha256.clone(),
        )
    } else {
        let bind = |role| {
            Sha256Digest::from_bytes(
                &serde_json::to_vec(&(
                    "colored_passthrough",
                    role,
                    &page.page_id,
                    &page.original_sha256,
                    &page.canonical_sha256,
                ))
                .unwrap_or_default(),
            )
        };
        (
            bind("mask"),
            bind("regions"),
            bind("context"),
            bind("layer"),
        )
    };
    Ok(ReviewEntry {
        run_id: run_id.to_owned(),
        page_id: page.page_id.clone(),
        item_id: item_id.to_owned(),
        stage: 5,
        artifact_rev: page.rendered_rev.unwrap_or_default(),
        source_sha256: page.canonical_sha256.clone(),
        mask_sha256: mask,
        region_map_sha256: region,
        context_sha256: context,
        layer_sha256: layer,
        rendered_sha256: pack.rendered_sha256.clone(),
        review_pack_sha256: pack.review_pack_sha256.clone(),
        reviewer_role: StageRole::Stage5aAdversarialReviewer,
        review_mode: ReviewMode::SequentialRolePass,
        worker_id: None,
        verdict: ReviewVerdict::Pass,
        defects: vec![],
        recorded_utc: String::new(),
    })
}

fn validate_identity(entry: &ReviewEntry, run_id: &str) -> ColorizerResult<()> {
    if entry.run_id != run_id
        || !valid_worker(run_id)
        || !valid_worker(&entry.item_id)
        || entry.stage != 5
        || entry.reviewer_role != StageRole::Stage5aAdversarialReviewer
        || entry
            .worker_id
            .as_deref()
            .is_some_and(|worker| !valid_worker(worker))
        || entry.review_mode == ReviewMode::IndependentAgent && entry.worker_id.is_none()
    {
        return Err(invalid("invalid review identity, role, or stage"));
    }
    timestamp(&entry.recorded_utc)?;
    Ok(())
}

fn validate_pass(entry: &ReviewEntry, run_id: &str, current: &Current) -> ColorizerResult<()> {
    validate_identity(entry, run_id)?;
    let recorded = timestamp(&entry.recorded_utc)?;
    if recorded > time::OffsetDateTime::now_utc() {
        return Err(invalid("review timestamp is in the future"));
    }
    if let Some(author) = &current.author {
        if recorded <= timestamp(&author.authored_utc)? {
            return Err(ColorizerError::Conflict(
                "review predates the current render or repair".into(),
            ));
        }
        if entry.review_mode == ReviewMode::IndependentAgent
            && entry
                .worker_id
                .as_ref()
                .is_some_and(|id| id == &author.worker_id || author.prior_workers.contains(id))
        {
            return Err(ColorizerError::Conflict(
                "independent review cannot be submitted by a render author or repairer".into(),
            ));
        }
    }
    Ok(())
}
