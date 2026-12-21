use crate::{
    cli::{Format, Qa},
    files::*,
};
use colorizer_io::{
    ExportFormat, ExportQuality, ExportSpec, export_current_project, export_preview, verify_package,
};
use colorizer_ir::*;
use colorizer_review::{
    PublicationApproval, QaPolicy, QaUpdate, record_review_with_lock, review_receipt_with_lock,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize, Serialize)]
struct RepairRounds {
    completed: Vec<RepairRound>,
    pending: Option<PendingRepair>,
}

#[derive(Deserialize, Serialize)]
struct PendingRepair {
    source_sha256: Sha256Digest,
    rendered_rev: Option<u64>,
    regions: Vec<Option<RegionId>>,
}

#[derive(Deserialize, Serialize)]
struct RepairRound {
    region_id: Option<RegionId>,
    rendered_rev: u64,
    qa_report_sha256: Sha256Digest,
}

impl RepairRounds {
    fn counts(&self) -> BTreeMap<Option<RegionId>, u32> {
        let mut counts = BTreeMap::<_, u32>::new();
        for receipt in &self.completed {
            let count = counts.entry(receipt.region_id.clone()).or_default();
            *count = count.saturating_add(1);
        }
        counts
    }
}

fn repair_rounds_file(page: &PageId) -> String {
    format!("review/{page}.repair-rounds.json")
}

fn complete_repair_round(
    root: &WorkRoot,
    project: &Project,
    page: &Page,
    report: &QaReport,
    digest: &Sha256Digest,
) -> ColorizerResult<()> {
    let Some(rendered_rev) = page.rendered_rev else {
        return Ok(());
    };
    let file = repair_rounds_file(&page.page_id);
    let Some(mut rounds) = optional::<RepairRounds>(&path(root, &file)?)? else {
        return Ok(());
    };
    let Some(pending) = rounds.pending.take() else {
        return Ok(());
    };
    if pending.source_sha256 != page.canonical_sha256 {
        return Err(ColorizerError::DigestMismatch(
            "pending repair source".into(),
        ));
    }
    if pending
        .rendered_rev
        .is_some_and(|before| before >= rendered_rev)
    {
        return Ok(());
    }
    let qa_file = path(root, format!("review/{}.qa.json", page.page_id))?;
    let evidence = crate::cmd_masks::verify_render_inputs(project, root, page)?;
    if !evidence.verified_original
        || evidence.rendered_sha256 != report.rendered_sha256
        || Sha256Digest::from_file(qa_file)? != *digest
    {
        return Err(ColorizerError::Conflict(format!(
            "repair evidence changed while checking {}",
            page.page_id
        )));
    }
    let counts = rounds.counts();
    for region_id in pending.regions {
        if counts.get(&region_id).copied().unwrap_or(0) < DEFAULT_MAX_REPAIR_ROUNDS
            && !rounds
                .completed
                .iter()
                .any(|r| r.rendered_rev == rendered_rev && r.region_id == region_id)
        {
            rounds.completed.push(RepairRound {
                region_id,
                rendered_rev,
                qa_report_sha256: digest.clone(),
            });
        }
    }
    crate::files::json(root, &file, &rounds)
}

fn refresh_qa(
    project_path: &Path,
    selected: Option<&str>,
    policy: Option<&QaPolicy>,
) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let lock = root.lock()?;
    let project = load_project_unlocked(&root)?;
    let mut paths = Vec::new();
    let mut updates = Vec::new();
    for page in pages(&project, selected)? {
        let update = QaUpdate::prepare(&project, &root, &page.page_id, policy, &lock)?;
        paths.extend(update.paths()?);
        if page.rendered_rev.is_some() {
            paths.push(RelativeWorkPath::new(repair_rounds_file(&page.page_id))?);
        }
        updates.push((page, update));
    }
    with_artifact_transaction(&root, &lock, &paths, || {
        let mut results = Vec::with_capacity(updates.len());
        for (page, update) in updates {
            let (report, digest, pack) = update.save()?;
            if let Some(digest) = digest {
                complete_repair_round(&root, &project, page, &report, &digest)?;
            }
            results.push(match pack {
                Some(pack) => value(pack)?,
                None => value(report)?,
            });
        }
        Ok(Value::Array(results))
    })
}

pub(crate) fn qa(action: Qa) -> ColorizerResult<Value> {
    match action {
        Qa::Repair { project: p } => repair(&p),
        Qa::Check {
            project: p,
            page,
            policy,
            ..
        } => {
            let policy = match policy {
                Some(path) => QaPolicy::load(path)?,
                None => QaPolicy::builtin()?,
            };
            refresh_qa(&p, page.as_deref(), Some(&policy))
        }
        Qa::ReviewPack { project: p, page } => refresh_qa(&p, page.as_deref(), None),
        Qa::VerifyReview { project: p, ledger } => {
            let root = open(&p)?;
            let lock = root.lock()?;
            let mut p = load_project_unlocked(&root)?;
            let paths = [RelativeWorkPath::new("review/ledger.json")?];
            let submitted = with_artifact_transaction(&root, &lock, &paths, || {
                if let Some(ledger) = ledger {
                    let ledger: ReviewLedger = read(&ledger)?;
                    if ledger.entries.iter().any(|entry| {
                        entry.verdict != ReviewVerdict::Pass || !entry.defects.is_empty()
                    }) {
                        colorizer_review::validate_review_submission_with_lock(
                            &p, &root, &ledger, &lock,
                        )?;
                        record_review_with_lock(&root, &ledger, &lock)?;
                        for page in &mut p.pages {
                            let passed = ledger
                                .entries
                                .iter()
                                .filter(|entry| entry.page_id == page.page_id)
                                .all(|entry| {
                                    entry.verdict == ReviewVerdict::Pass && entry.defects.is_empty()
                                });
                            page.review_rev = if passed {
                                page.review_artifact_revision()
                            } else {
                                None
                            };
                        }
                        if p.status == ProjectStatus::Completed {
                            p.status = ProjectStatus::ReviewRequired;
                        }
                        commit_project_with_lock(&root, &p, &lock)?;
                        return Ok(None);
                    }
                    record_review_with_lock(&root, &ledger, &lock)?;
                }
                let receipt = review_receipt_with_lock(&p, &root, &lock)?;
                for page in &mut p.pages {
                    page.review_rev = receipt
                        .entries
                        .iter()
                        .find(|e| {
                            e.page_id == page.page_id
                                && e.item_id == "full_page"
                                && Some(e.artifact_rev) == page.review_artifact_revision()
                        })
                        .map(|e| e.artifact_rev);
                }
                commit_project_with_lock(&root, &p, &lock)?;
                Ok(Some(value(receipt)?))
            })?;
            submitted.ok_or_else(|| ColorizerError::Conflict("unresolved review findings".into()))
        }
        Qa::Package {
            project: p,
            package,
        } => {
            let root = open(&p)?;
            let approval = PublicationApproval::acquire(&root, None)?;
            let report = verify_package(approval.project(), &root, &package)?;
            approval.check_current()?;
            value(report)
        }
    }
}

pub(crate) fn export(
    project_path: &Path,
    out: PathBuf,
    format: Option<Format>,
    preview: bool,
    quality: ExportQuality,
) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let format = format.map(ExportFormat::from).unwrap_or_else(|| {
        match out
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("cbz") => ExportFormat::Cbz,
            Some("pdf") => ExportFormat::Pdf,
            _ => ExportFormat::PngDir,
        }
    });
    let spec = ExportSpec {
        format,
        path: out,
        quality: if preview {
            ExportQuality::Lossless
        } else {
            quality
        },
    };
    if preview {
        let _lock = root.lock()?;
        let p = load_project_unlocked(&root)?;
        colorizer_ir::cast::require_approval(&root, &p)?;
        return value(export_preview(&p, &root, &spec)?);
    }
    value(export_current_project(&root, &spec)?)
}

pub(crate) fn reopen(project_path: &Path, page: &str) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut project = load_project_unlocked(&root)?;
    let page_id = PageId::new(page)?;
    let selected = project
        .pages
        .iter_mut()
        .find(|candidate| candidate.page_id == page_id)
        .ok_or_else(|| invalid("repair page does not exist"))?;
    let reopened = selected.layer_rev.is_some()
        || selected.rendered_rev.is_some()
        || selected.review_rev.is_some();
    if reopened {
        selected.invalidate_color();
        project.status = ProjectStatus::InProgress;
        commit_project_with_lock(&root, &project, &lock)?;
    }
    Ok(json!({"page_id": page_id, "reopened": reopened}))
}

pub(crate) fn repair(project_path: &Path) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
    let mut paths = p
        .pages
        .iter()
        .map(|page| RelativeWorkPath::new(repair_rounds_file(&page.page_id)))
        .collect::<ColorizerResult<Vec<_>>>()?;
    paths.push(RelativeWorkPath::new("review/repair-plan.json")?);
    with_artifact_transaction(&root, &lock, &paths, || {
        let mut plans = Vec::new();
        for page in &p.pages {
            let Some(mut report) = colorizer_review::current_repair_report(&p, &root, page, &lock)?
            else {
                continue;
            };
            let visual = colorizer_review::current_visual_findings_with_lock(
                &p, &root, page, &report, &lock,
            )?;
            report.measured_findings.extend(visual);
            let file = repair_rounds_file(&page.page_id);
            let prior = optional::<RepairRounds>(&path(&root, &file)?)?;
            let mut rounds = prior.unwrap_or_default();
            if let Some(pending) = &rounds.pending
                && (pending.source_sha256 != page.canonical_sha256
                    || page.rendered_rev > pending.rendered_rev)
            {
                return Err(ColorizerError::Conflict(format!(
                    "repair for {} needs a completed recheck. Restore its inputs and run qa check with the original policy",
                    page.page_id
                )));
            }
            let plan = plan_repairs(&p, &report, &rounds.counts())?;
            let regions: Vec<_> = plan
                .items
                .iter()
                .filter(|item| item.disposition == RepairDisposition::Ready)
                .map(|item| item.region_id.clone())
                .collect();
            if !regions.is_empty() && rounds.pending.is_none() {
                rounds.pending = Some(PendingRepair {
                    source_sha256: report.source_sha256,
                    rendered_rev: page.rendered_rev,
                    regions,
                });
                crate::files::json(&root, &file, &rounds)?;
            }
            plans.push(plan);
        }
        if plans.is_empty() {
            return Err(ColorizerError::MissingArtifact(
                "QA reports; run qa check first".into(),
            ));
        }
        let blocked = plans.iter().any(|p| p.blocked);
        crate::files::json(&root, "review/repair-plan.json", &plans)?;
        if blocked && p.status != ProjectStatus::Blocked {
            p.status = ProjectStatus::Blocked;
            commit_project_with_lock(&root, &p, &lock)?;
        }
        Ok(json!({"blocked":blocked,"plans":plans}))
    })
}
