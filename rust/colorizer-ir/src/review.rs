use crate::{
    ColorizerError, ColorizerResult, DEFAULT_MAX_REPAIR_ROUNDS, PageId, Project, RegionId,
    Sha256Digest, StageRole,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DefectCode {
    ProtectedPixelChanged,
    SourceMutated,
    BubbleMaskIncomplete,
    TextOrSfxTinted,
    InkDetailLost,
    ScreentoneChanged,
    ColorBleed,
    WrongCharacterState,
    PaletteDrift,
    StyleDrift,
    NewChromaContour,
    CropAlignmentFailed,
    ArtifactNotOriginal,
    StaleReceipt,
    RegionUnresolved,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    HardFail,
    Warning,
    Info,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DefectFinding {
    pub code: DefectCode,
    pub severity: FindingSeverity,
    pub page_id: PageId,
    #[serde(default)]
    pub region_id: Option<RegionId>,
    pub message: String,
    #[serde(default)]
    pub measured_value: Option<f64>,
    #[serde(default)]
    pub threshold: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QaReport {
    pub page_id: PageId,
    pub policy_version: String,
    pub passed: bool,
    #[serde(default)]
    pub hard_gate_failures: Vec<DefectFinding>,
    #[serde(default)]
    pub measured_findings: Vec<DefectFinding>,
    pub protected_changed_pixels: u64,
    pub editable_coverage_ratio: f32,
    pub source_sha256: Sha256Digest,
    pub rendered_sha256: Sha256Digest,
}
impl QaReport {
    pub fn clears_hard_gates(&self) -> bool {
        !self.policy_version.trim().is_empty()
            && self.passed
            && self.protected_changed_pixels == 0
            && self.hard_gate_failures.is_empty()
            && self
                .measured_findings
                .iter()
                .all(|f| f.severity != FindingSeverity::HardFail)
            && (0.0..=1.0).contains(&self.editable_coverage_ratio)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewMode {
    SequentialRolePass,
    IndependentAgent,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Pass,
    Fail,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewEntry {
    pub run_id: String,
    pub page_id: PageId,
    pub item_id: String,
    pub stage: u8,
    pub artifact_rev: u64,
    pub source_sha256: Sha256Digest,
    pub mask_sha256: Sha256Digest,
    pub region_map_sha256: Sha256Digest,
    pub context_sha256: Sha256Digest,
    pub layer_sha256: Sha256Digest,
    pub rendered_sha256: Sha256Digest,
    pub review_pack_sha256: Sha256Digest,
    pub reviewer_role: StageRole,
    pub review_mode: ReviewMode,
    #[serde(default)]
    pub worker_id: Option<String>,
    pub verdict: ReviewVerdict,
    #[serde(default)]
    pub defects: Vec<DefectFinding>,
    pub recorded_utc: String,
}
impl ReviewEntry {
    fn key(&self) -> (&PageId, &str, u8, u64) {
        (&self.page_id, &self.item_id, self.stage, self.artifact_rev)
    }
    fn hashes(&self) -> [&Sha256Digest; 7] {
        [
            &self.source_sha256,
            &self.mask_sha256,
            &self.region_map_sha256,
            &self.context_sha256,
            &self.layer_sha256,
            &self.rendered_sha256,
            &self.review_pack_sha256,
        ]
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewLedger {
    pub schema_version: u32,
    pub run_id: String,
    #[serde(default)]
    pub entries: Vec<ReviewEntry>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewReceipt {
    pub schema_version: u32,
    pub run_id: String,
    pub ledger_sha256: Sha256Digest,
    #[serde(default)]
    pub entries: Vec<ReviewEntry>,
    pub verified_utc: String,
}
impl ReviewLedger {
    pub fn validate_bindings(&self, expected: &[ReviewEntry]) -> ColorizerResult<()> {
        crate::document::check_schema(self.schema_version)?;
        crate::digest::validate_id(&self.run_id)?;
        let keys: BTreeMap<_, _> = expected.iter().map(|e| (e.key(), e)).collect();
        if expected.is_empty() || keys.len() != expected.len() {
            return Err(ColorizerError::Validation(
                "expected review items must be nonempty and unique".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        for row in &self.entries {
            if row.run_id != self.run_id
                || row.stage != 5
                || row.reviewer_role != StageRole::Stage5aAdversarialReviewer
                || row.recorded_utc.trim().is_empty()
                || row.review_mode == ReviewMode::IndependentAgent
                    && row.worker_id.as_ref().is_none_or(|s| s.trim().is_empty())
            {
                return Err(ColorizerError::Validation(
                    "invalid review identity, role, or stage".into(),
                ));
            }
            if !seen.insert(row.key()) {
                return Err(ColorizerError::DuplicateKey(row.item_id.clone()));
            }
            let target = keys
                .get(&row.key())
                .ok_or_else(|| ColorizerError::Conflict("unknown or stale review item".into()))?;
            if row.hashes() != target.hashes() {
                return Err(ColorizerError::DigestMismatch("review binding".into()));
            }
            if row.defects.iter().any(|finding| {
                finding.page_id != row.page_id
                    || finding.message.trim().is_empty()
                    || finding.measured_value.is_some_and(|v| !v.is_finite())
                    || finding.threshold.is_some_and(|v| !v.is_finite())
            }) {
                return Err(ColorizerError::Validation("invalid review finding".into()));
            }
        }
        if seen.len() != keys.len() {
            return Err(ColorizerError::MissingArtifact("review coverage".into()));
        }
        Ok(())
    }

    pub fn verify(&self, expected: &[ReviewEntry]) -> ColorizerResult<ReviewReceipt> {
        self.validate_bindings(expected)?;
        if self
            .entries
            .iter()
            .any(|row| row.verdict != ReviewVerdict::Pass || !row.defects.is_empty())
        {
            return Err(ColorizerError::Conflict(
                "unresolved review findings".into(),
            ));
        }
        Ok(ReviewReceipt {
            schema_version: self.schema_version,
            run_id: self.run_id.clone(),
            ledger_sha256: Sha256Digest::from_bytes(&serde_json::to_vec(self)?),
            entries: self.entries.clone(),
            verified_utc: crate::document::now()?,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PublicationGate {
    pub allowed: bool,
    #[serde(default)]
    pub blockers: Vec<String>,
}
impl PublicationGate {
    pub fn check(
        project: &Project,
        reports: &[QaReport],
        ledger: &ReviewLedger,
        expected: &[ReviewEntry],
    ) -> Self {
        let mut blockers = Vec::new();
        if project.pages.is_empty() {
            blockers.push("no pages to publish".to_owned());
        }
        let current: BTreeMap<_, _> = reports.iter().map(|r| (&r.page_id, r)).collect();
        if current.len() != reports.len() || current.len() != project.pages.len() {
            blockers.push("QA page coverage is not exact".into());
        }
        for page in &project.pages {
            let report = current.get(&page.page_id);
            if report.is_none_or(|r| {
                !r.clears_hard_gates()
                    || r.source_sha256 != page.canonical_sha256
                    || page.rendered_rev.is_none() && r.rendered_sha256 != page.canonical_sha256
            }) || !expected.iter().any(|e| {
                e.page_id == page.page_id
                    && e.item_id == "page"
                    && Some(e.artifact_rev) == page.review_artifact_revision()
                    && report.is_some_and(|r| {
                        e.rendered_sha256 == r.rendered_sha256 && e.source_sha256 == r.source_sha256
                    })
            }) {
                blockers.push(format!(
                    "missing current QA or page review for {}",
                    page.page_id
                ));
            }
        }
        if let Err(e) = ledger.verify(expected) {
            blockers.push(e.to_string());
        }
        Self {
            allowed: blockers.is_empty(),
            blockers,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairDisposition {
    Ready,
    Blocked,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RepairItem {
    pub region_id: Option<RegionId>,
    pub round: u32,
    pub disposition: RepairDisposition,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RepairPlan {
    pub page_id: PageId,
    pub blocked: bool,
    #[serde(default)]
    pub items: Vec<RepairItem>,
}

pub fn plan_repairs(
    project: &Project,
    report: &QaReport,
    completed_rounds: &BTreeMap<Option<RegionId>, u32>,
) -> ColorizerResult<RepairPlan> {
    let page = project
        .pages
        .iter()
        .find(|p| p.page_id == report.page_id)
        .ok_or_else(|| ColorizerError::Validation("unknown repair page".into()))?;
    if page.canonical_sha256 != report.source_sha256 {
        return Err(ColorizerError::DigestMismatch("repair source".into()));
    }
    let mut regions = BTreeSet::new();
    for defect in report
        .hard_gate_failures
        .iter()
        .chain(&report.measured_findings)
    {
        if defect.page_id != report.page_id {
            return Err(ColorizerError::Validation(
                "cross-page repair finding".into(),
            ));
        }
        if defect.severity != FindingSeverity::Info {
            regions.insert(defect.region_id.clone());
        }
    }
    if !report.clears_hard_gates() && regions.is_empty() {
        regions.insert(None);
    }
    let items: Vec<_> = regions
        .into_iter()
        .map(|region_id| {
            let past = completed_rounds
                .get(&region_id)
                .copied()
                .unwrap_or_default();
            let disposition = if past >= DEFAULT_MAX_REPAIR_ROUNDS {
                RepairDisposition::Blocked
            } else {
                RepairDisposition::Ready
            };
            RepairItem {
                region_id,
                round: past.saturating_add(1).min(DEFAULT_MAX_REPAIR_ROUNDS),
                disposition,
            }
        })
        .collect();
    Ok(RepairPlan {
        page_id: report.page_id.clone(),
        blocked: items
            .iter()
            .any(|i| i.disposition == RepairDisposition::Blocked),
        items,
    })
}
