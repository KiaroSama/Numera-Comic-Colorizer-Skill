use crate::{
    cli::{Format, Qa},
    files::*,
};
use colorizer_io::{
    ExportFormat, ExportQuality, ExportSpec, export_preview, export_project, verify_package,
};
use colorizer_ir::*;
use colorizer_review::{
    QaPolicy, build_review_pack, check_page, publication_gate, record_review, review_receipt,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(crate) fn qa(action: Qa) -> ColorizerResult<Value> {
    match action {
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
                crate::files::json(&root, format!("review/{}.qa.json", page.page_id), &report)?;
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
            let (root, mut p) = project(&p)?;
            if let Some(ledger) = ledger {
                record_review(&root, &read(&ledger)?)?;
            }
            let receipt = review_receipt(&p, &root)?;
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
            commit_project(&root, &p)?;
            value(receipt)
        }
        Qa::Package {
            project: p,
            package,
        } => {
            let (root, p) = project(&p)?;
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
    let (root, p) = project(project_path)?;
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
    let gate = publication_gate(&p, &root)?;
    if !gate.allowed {
        return Err(ColorizerError::Conflict(format!(
            "publication blocked: {}",
            gate.blockers.join("; ")
        )));
    }
    export_project(&p, &root, &spec)?;
    value(verify_package(&p, &root, &spec.path)?)
}

pub(crate) fn repair(project_path: &Path) -> ColorizerResult<Value> {
    let (root, mut p) = project(project_path)?;
    let mut plans = Vec::new();
    for page in &p.pages {
        let Some(report) =
            optional::<QaReport>(&path(&root, format!("review/{}.qa.json", page.page_id))?)?
        else {
            continue;
        };
        let rounds: Vec<(Option<RegionId>, u32)> = optional(&path(
            &root,
            format!("review/{}.repair-rounds.json", page.page_id),
        )?)?
        .unwrap_or_default();
        let rounds: BTreeMap<_, _> = rounds.into_iter().collect();
        plans.push(plan_repairs(&p, &report, &rounds)?);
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
        commit_project(&root, &p)?;
    }
    Ok(json!({"blocked":blocked,"plans":plans}))
}
