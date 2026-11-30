use crate::{
    cli::{Format, Qa},
    files::*,
};
use colorizer_io::{
    ExportFormat, ExportQuality, ExportSpec, export_preview, export_project, verify_package,
};
use colorizer_ir::*;
use colorizer_review::{
    QaPolicy, build_review_pack, check_page, publication_gate_with_lock, record_review_with_lock,
    review_receipt_with_lock,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
) -> ColorizerResult<()> {
    let Some(rendered_rev) = page.rendered_rev else {
        return Ok(());
    };
    let _lock = root.lock()?;
    let file = repair_rounds_file(&page.page_id);
    let Some(mut rounds) = optional::<RepairRounds>(&path(root, &file)?)? else {
        return Ok(());
    };
    let Some(pending) = rounds.pending.take() else {
        return Ok(());
    };
    if pending.source_sha256 != page.canonical_sha256
        || pending
            .rendered_rev
            .is_some_and(|before| before >= rendered_rev)
    {
        return Ok(());
    }
    let current = load_project_unlocked(root)?;
    let qa_file = path(root, format!("review/{}.qa.json", page.page_id))?;
    if current.revision != project.revision || read::<QaReport>(&qa_file)? != *report {
        return Ok(());
    }
    let evidence: colorizer_review::RenderEvidence = read(&path(
        root,
        format!("rendered/{}.evidence.json", page.page_id),
    )?)?;
    if evidence.page_id != page.page_id
        || evidence.rendered_rev != rendered_rev
        || evidence.canonical_sha256 != page.canonical_sha256
        || evidence.rendered_sha256 != report.rendered_sha256
    {
        return Ok(());
    }
    let digest = Sha256Digest::from_file(qa_file)?;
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
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(crate) fn qa(action: Qa) -> ColorizerResult<Value> {
    match action {
        Qa::Repair { project: p } => repair(&p),
        Qa::Check {
            project: p,
            page,
            policy,
        } => {
            let (root, p) = project(&p)?;
            let policy = match policy {
                Some(path) => QaPolicy::load(path)?,
                None => QaPolicy::builtin()?,
            };
            let mut reports = Vec::new();
            for page in pages(&p, page.as_deref())? {
                let report = check_page(&p, &root, &page.page_id, &policy)?;
                complete_repair_round(&root, &p, page, &report)?;
                reports.push(report);
            }
            value(reports)
        }
        Qa::ReviewPack { project: p, page } => {
            let (root, p) = project(&p)?;
            let policy = QaPolicy::builtin()?;
            let mut packs = Vec::new();
            for page in pages(&p, page.as_deref())? {
                let report = check_page(&p, &root, &page.page_id, &policy)?;
                packs.push(build_review_pack(&p, &root, &page.page_id, &report)?);
            }
            value(packs)
        }
        Qa::VerifyReview { project: p, ledger } => {
            let root = open(&p)?;
            let lock = root.lock()?;
            let mut p = load_project_unlocked(&root)?;
            let paths = [RelativeWorkPath::new("review/ledger.json")?];
            with_artifact_transaction(&root, &lock, &paths, || {
                if let Some(ledger) = ledger {
                    record_review_with_lock(&root, &read(&ledger)?, &lock)?;
                }
                let receipt = review_receipt_with_lock(&p, &root, &lock)?;
                for page in &mut p.pages {
                    page.review_rev = receipt
                        .entries
                        .iter()
                        .find(|e| {
                            e.page_id == page.page_id
                                && e.item_id == "full_page"
                                && Some(e.artifact_rev) == page.rendered_rev
                        })
                        .map(|e| e.artifact_rev);
                }
                commit_project_with_lock(&root, &p, &lock)?;
                value(receipt)
            })
        }
        Qa::Package {
            project: p,
            package,
        } => {
            let root = open(&p)?;
            let _lock = root.lock()?;
            let p = load_project_unlocked(&root)?;
            value(verify_package(&p, &root, &package)?)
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
    let lock = root.lock()?;
    let p = load_project_unlocked(&root)?;
    colorizer_ir::cast::require_approval(&root, &p)?;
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
        return value(export_preview(&p, &root, &spec)?);
    }
    let gate = publication_gate_with_lock(&p, &root, &lock)?;
    if !gate.allowed {
        return Err(ColorizerError::Conflict(format!(
            "publication blocked: {}",
            gate.blockers.join("; ")
        )));
    }
    value(export_project(&p, &root, &spec)?)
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
            let Some(report) =
                optional::<QaReport>(&path(&root, format!("review/{}.qa.json", page.page_id))?)?
            else {
                continue;
            };
            if report.page_id != page.page_id {
                return Err(invalid("QA report does not match its repair page"));
            }
            let file = repair_rounds_file(&page.page_id);
            let prior = optional::<RepairRounds>(&path(&root, &file)?)?;
            let mut rounds = prior.unwrap_or_default();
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
