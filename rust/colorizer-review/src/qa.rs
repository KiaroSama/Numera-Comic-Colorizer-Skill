use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use colorcore_rs::{
    CanonicalImage, ComposeOptions, CorrespondenceThresholds, MaskBuffers, RegionColorPlan,
    check_spatial_correspondence, count_protected_pixel_diffs, relative_luminance,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, DefectCode as Code, DefectFinding, FindingSeverity, Page,
    PageId, Project, QaReport, RegionId, RelativeWorkPath, ReviewStatus, Sha256Digest, WorkRoot,
    WorkspaceLock,
};

use crate::{
    QaPolicy, ReviewPack,
    evidence::{self, Current, EditInputs, SourceDigests},
    files::{self, invalid},
    pack,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedQa<'a> {
    #[serde(flatten)]
    report: QaReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rendered_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repair_policy: Option<Cow<'a, QaPolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repair_policy_sha256: Option<Sha256Digest>,
}

impl SavedQa<'_> {
    // A valid measurement can still find defects. Unavailable inputs or an
    // unverified original leave the pending repair open for another check.
    fn has_measurement(&self) -> bool {
        !self.report.hard_gate_failures.iter().any(|finding| {
            matches!(
                finding.code,
                Code::StaleReceipt | Code::SourceMutated | Code::ArtifactNotOriginal
            )
        })
    }

    fn measured_render(&self) -> bool {
        self.rendered_rev.is_some() && self.has_measurement()
    }

    fn validate_refresh(&self, next: &SavedQa<'_>) -> ColorizerResult<()> {
        // Older reports lack a policy digest. A pack refresh must not replace a
        // measurement on the same render if the recorded criteria cannot explain it.
        if self.report.page_id != next.report.page_id
            || self.report.source_sha256 != next.report.source_sha256
            || ((self.rendered_rev.is_none() || self.rendered_rev == next.rendered_rev)
                && self.report.rendered_sha256 == next.report.rendered_sha256
                && self.has_measurement()
                && next.measured_render()
                && self.report != next.report)
        {
            return Err(stale_report(&next.report.page_id));
        }
        Ok(())
    }
}

fn stale_report(page_id: &PageId) -> ColorizerError {
    ColorizerError::Conflict(format!(
        "QA report for {page_id} is stale. Please run qa check for this page using the original policy"
    ))
}

fn policy_digest(policy: &QaPolicy) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(policy)?))
}

fn report_path(page_id: &PageId) -> ColorizerResult<RelativeWorkPath> {
    RelativeWorkPath::new(format!("review/{page_id}.qa.json"))
}

/// A measurement held under the workspace lock until its report and any review
/// images can be saved in the same transaction as the repair receipts.
pub struct QaUpdate<'a> {
    project: &'a Project,
    root: &'a WorkRoot,
    page: &'a Page,
    saved: SavedQa<'a>,
    include_pack: bool,
}

impl<'a> QaUpdate<'a> {
    /// An explicit check selects a policy. A pack refresh retains the last one.
    pub fn prepare(
        project: &'a Project,
        root: &'a WorkRoot,
        page_id: &PageId,
        policy: Option<&'a QaPolicy>,
        lock: &'a WorkspaceLock,
    ) -> ColorizerResult<Self> {
        root.validate_lock(lock)?;
        let page = files::page(project, page_id)?;
        let builtin = QaPolicy::builtin()?;
        let mut prior = if policy.is_none() {
            let prior = saved_qa(root, page_id)?.map(|(saved, _)| saved);
            if prior.is_none()
                && files::path(root, format!("review/{page_id}/pack.json"))?.try_exists()?
            {
                return Err(missing_report(page_id));
            }
            prior
        } else {
            None
        };
        // All pages in one explicit check share the selected policy. A pack
        // refresh owns the policy it read from that particular page's report.
        let repair_policy = match policy {
            Some(selected) => (selected != &builtin).then_some(Cow::Borrowed(selected)),
            None => prior.as_mut().and_then(|saved| saved.repair_policy.take()),
        };
        let report = inspect_page(
            project,
            root,
            page,
            repair_policy.as_deref().unwrap_or(&builtin),
        )?;
        let saved = SavedQa {
            report,
            rendered_rev: page.rendered_rev,
            repair_policy_sha256: repair_policy.as_deref().map(policy_digest).transpose()?,
            repair_policy,
        };
        if let Some(previous) = prior {
            previous.validate_refresh(&saved)?;
        }
        Ok(Self {
            project,
            root,
            page,
            saved,
            include_pack: policy.is_none(),
        })
    }

    pub fn paths(&self) -> ColorizerResult<Vec<RelativeWorkPath>> {
        let mut paths = vec![report_path(&self.page.page_id)?];
        if self.include_pack {
            paths.extend(pack::artifact_paths(&self.saved.report)?);
        }
        Ok(paths)
    }

    fn write_report(&self) -> ColorizerResult<Sha256Digest> {
        let file = self.root.resolve(&report_path(&self.page.page_id)?)?;
        let bytes = files::bounded_json_bytes(&self.saved)?;
        files::atomic_write(&file, &bytes)?;
        Ok(Sha256Digest::from_bytes(&bytes))
    }

    /// Enroll all paths returned by `paths` before applying the update.
    /// Only a verified render provides a report digest for a repair receipt.
    pub fn save(self) -> ColorizerResult<(QaReport, Option<Sha256Digest>, Option<ReviewPack>)> {
        let digest = self.write_report()?;
        let pack = if self.include_pack {
            let current = Current::load(self.project, self.root, self.page)?;
            Some(pack::write_pack(
                &current,
                self.root,
                self.page,
                &self.saved.report,
                self.saved.repair_policy_sha256.as_ref(),
            )?)
        } else {
            None
        };
        let receipt = self.saved.measured_render().then_some(digest);
        Ok((self.saved.report, receipt, pack))
    }
}

pub fn check_page(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
    policy: &QaPolicy,
) -> ColorizerResult<QaReport> {
    let lock = root.lock()?;
    let update = QaUpdate::prepare(project, root, page_id, Some(policy), &lock)?;
    update.write_report()?;
    Ok(update.saved.report)
}

/// Review-pack refreshes observations using the page's last explicit QA policy.
pub fn check_page_for_review(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
) -> ColorizerResult<QaReport> {
    let lock = root.lock()?;
    let update = QaUpdate::prepare(project, root, page_id, None, &lock)?;
    update.write_report()?;
    Ok(update.saved.report)
}

/// Remeasure the saved QA finding under the same lock as the repair plan.
pub fn current_repair_report(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    lock: &WorkspaceLock,
) -> ColorizerResult<Option<QaReport>> {
    root.validate_lock(lock)?;
    let Some((saved, _)) = saved_qa(root, &page.page_id)? else {
        return Ok(None);
    };
    if saved.report.page_id != page.page_id {
        return Err(invalid("QA report does not match its repair page"));
    }
    let _ = verify_measurement(
        project,
        root,
        page,
        &saved,
        &QaPolicy::builtin()?,
        &mut SourceDigests::default(),
    )?;
    Ok(Some(saved.report))
}

fn saved_qa(
    root: &WorkRoot,
    page_id: &PageId,
) -> ColorizerResult<Option<(SavedQa<'static>, Sha256Digest)>> {
    let file = root.resolve(&report_path(page_id)?)?;
    let bytes = match files::read(&file, files::METADATA_LIMIT) {
        Ok(bytes) => bytes,
        Err(ColorizerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let saved: SavedQa<'static> = serde_json::from_slice(&bytes)?;
    if saved.repair_policy_sha256.is_some()
        && saved
            .repair_policy
            .as_deref()
            .map(policy_digest)
            .transpose()?
            != saved.repair_policy_sha256
    {
        return Err(ColorizerError::Conflict(format!(
            "QA policy for {page_id} is missing or changed. Run qa check with the original policy"
        )));
    }
    Ok(Some((saved, Sha256Digest::from_bytes(&bytes))))
}

fn missing_report(page_id: &PageId) -> ColorizerError {
    ColorizerError::MissingArtifact(format!(
        "QA report for {page_id}. Please run qa check with the original policy"
    ))
}

fn verify_measurement(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    saved: &SavedQa<'_>,
    builtin: &QaPolicy,
    digests: &mut SourceDigests,
) -> ColorizerResult<Option<Current>> {
    if saved.rendered_rev != page.rendered_rev {
        return Err(stale_report(&page.page_id));
    }
    let policy = saved.repair_policy.as_deref().unwrap_or(builtin);
    let (report, current) = measure(project, root, page, policy, digests)?;
    if report != saved.report {
        return Err(stale_report(&page.page_id));
    }
    Ok(current)
}

pub(crate) fn review_report(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    inspected: Option<&Sha256Digest>,
) -> ColorizerResult<(QaReport, Option<Sha256Digest>, Current)> {
    review_report_in_pass(
        project,
        root,
        page,
        inspected,
        &mut SourceDigests::default(),
    )
}

pub(crate) fn review_report_in_pass(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    inspected: Option<&Sha256Digest>,
    digests: &mut SourceDigests,
) -> ColorizerResult<(QaReport, Option<Sha256Digest>, Current)> {
    let (saved, digest) =
        saved_qa(root, &page.page_id)?.ok_or_else(|| missing_report(&page.page_id))?;
    // Publication already measured the pixels under this lock. The ledger
    // revalidates the render and must see exactly the report that passed.
    let measured = if let Some(expected) = inspected {
        if *expected != digest {
            return Err(ColorizerError::DigestMismatch(format!(
                "QA report for {}",
                page.page_id
            )));
        }
        None
    } else {
        verify_measurement(project, root, page, &saved, &QaPolicy::builtin()?, digests)?
    };
    // Only share pixels from this measurement under this lock. Publication and
    // unchanged color pages have no in-memory render to reuse.
    let current = match measured {
        Some(current) => current,
        None => Current::load_in_pass(project, root, page, digests)?,
    };
    // Legacy reports can carry a policy without its digest. Bind those
    // criteria too, using the same decoded policy as the measurement.
    let policy = saved
        .repair_policy
        .as_deref()
        .map(policy_digest)
        .transpose()?;
    Ok((saved.report, policy, current))
}

/// Always enforce the built-in quality floor, then any additional checks the
/// operator selected for this page. A visual pass cannot waive either policy.
pub(crate) fn inspect_for_publication(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    builtin: &QaPolicy,
    digests: &mut SourceDigests,
) -> ColorizerResult<(QaReport, Sha256Digest)> {
    let (saved, digest) =
        saved_qa(root, &page.page_id)?.ok_or_else(|| missing_report(&page.page_id))?;
    if saved.repair_policy.is_some() {
        let floor = measure(project, root, page, builtin, digests)?.0;
        if !floor.clears_hard_gates() {
            return Ok((floor, digest));
        }
    }
    let _ = verify_measurement(project, root, page, &saved, builtin, digests)?;
    Ok((saved.report, digest))
}

pub(crate) fn inspect_page(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    policy: &QaPolicy,
) -> ColorizerResult<QaReport> {
    Ok(measure(project, root, page, policy, &mut SourceDigests::default())?.0)
}

fn measure(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    policy: &QaPolicy,
    digests: &mut SourceDigests,
) -> ColorizerResult<(QaReport, Option<Current>)> {
    policy.validate()?;
    let passthrough = evidence::passthrough(page);
    let rendered_path = evidence::rendered_path(root, &page.page_id)?;
    let render = if passthrough {
        Ok(page.canonical_sha256.clone())
    } else {
        files::digest(&rendered_path, Page::MAX_PNG_BYTES)
    };
    let mut qa = QaReport {
        page_id: page.page_id.clone(),
        policy_version: policy.policy_version.clone(),
        passed: false,
        hard_gate_failures: vec![],
        measured_findings: vec![],
        protected_changed_pixels: 0,
        editable_coverage_ratio: 0.0,
        source_sha256: page.canonical_sha256.clone(),
        rendered_sha256: render
            .as_ref()
            .cloned()
            .unwrap_or_else(|_| Sha256Digest::from_bytes(b"missing rendered page")),
    };
    if let Err(error) = digests.verify(root, page) {
        hard(
            &mut qa,
            Code::SourceMutated,
            None,
            format!("source bytes are missing or changed: {error}"),
            None,
        );
        return Ok((qa, None));
    }
    if passthrough {
        qa.passed = true;
        return Ok((qa, None));
    }
    let output = match render
        .and_then(|digest| files::canonical(&rendered_path, page, &digest, Page::MAX_PNG_BYTES))
    {
        Ok(image) => image,
        Err(error) => {
            hard(
                &mut qa,
                Code::CropAlignmentFailed,
                None,
                format!("rendered page cannot be aligned: {error}"),
                None,
            );
            hard(
                &mut qa,
                Code::StaleReceipt,
                None,
                "rendered page cannot be verified",
                None,
            );
            return Ok((qa, None));
        }
    };
    let source = files::canonical(
        &root.resolve(&page.canonical_relpath)?,
        page,
        &page.canonical_sha256,
        Page::MAX_INPUT_BYTES,
    )?;
    let planes = match evidence::load_masks(root, page) {
        Ok((manifest, masks)) => {
            qa.editable_coverage_ratio = ratio(
                masks.e.iter().filter(|&&v| v != 0).count() as u64,
                masks.e.len() as u64,
            ) as f32;
            qa.protected_changed_pixels = count_protected_pixel_diffs(&source, &output, &masks)
                .map_err(|error| invalid(error.to_string()))?;
            if qa.protected_changed_pixels != 0 {
                let pixels = qa.protected_changed_pixels as f64;
                hard(
                    &mut qa,
                    Code::ProtectedPixelChanged,
                    None,
                    "protected pixels, zero-coverage pixels, or source alpha changed",
                    Some((pixels, 0.0)),
                );
            }
            (manifest, masks)
        }
        Err(error) => {
            hard(
                &mut qa,
                Code::StaleReceipt,
                None,
                format!("current protection cannot be verified: {error}"),
                None,
            );
            return Ok((qa, None));
        }
    };
    let current = match EditInputs::from_masks(project, root, page, planes) {
        Ok(mut edit) => {
            if edit.rendered_sha256 != qa.rendered_sha256 {
                return Err(ColorizerError::DigestMismatch(
                    "render changed during QA".into(),
                ));
            }
            let author = match edit.author(project, root, page) {
                Ok(record) => {
                    if !record.verified_original {
                        hard(
                            &mut qa,
                            Code::ArtifactNotOriginal,
                            None,
                            "render was derived from an unverified original candidate",
                            None,
                        );
                    }
                    Some(record)
                }
                Err(error) => {
                    hard(
                        &mut qa,
                        Code::StaleReceipt,
                        None,
                        format!("current render provenance cannot be verified: {error}"),
                        None,
                    );
                    None
                }
            };
            evaluate(&mut qa, &source, &output, &edit, policy)?;
            author.map(|author| Current {
                source,
                output,
                edit: Some(edit),
                author: Some(author),
            })
        }
        Err(error) => {
            hard(
                &mut qa,
                Code::StaleReceipt,
                None,
                format!("current render inputs cannot be verified: {error}"),
                None,
            );
            None
        }
    };
    qa.passed = qa.hard_gate_failures.is_empty();
    Ok((qa, current))
}

mod measurements;
use measurements::evaluate;

fn ratio(numerator: u64, denominator: u64) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn hard(
    qa: &mut QaReport,
    code: Code,
    region_id: Option<RegionId>,
    message: impl Into<String>,
    measurement: Option<(f64, f64)>,
) {
    let finding = DefectFinding {
        code,
        severity: FindingSeverity::HardFail,
        page_id: qa.page_id.clone(),
        region_id,
        message: message.into(),
        measured_value: measurement.map(|m| m.0),
        threshold: measurement.map(|m| m.1),
    };
    if measurement.is_some() {
        qa.measured_findings.push(finding.clone());
    }
    qa.hard_gate_failures.push(finding);
}
