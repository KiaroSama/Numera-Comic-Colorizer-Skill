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
    evidence::{self, Current, EditInputs},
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
    let _ = verify_measurement(project, root, page, &saved, &QaPolicy::builtin()?)?;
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
) -> ColorizerResult<Option<Current>> {
    if saved.rendered_rev != page.rendered_rev {
        return Err(stale_report(&page.page_id));
    }
    let policy = saved.repair_policy.as_deref().unwrap_or(builtin);
    let (report, current) = measure(project, root, page, policy)?;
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
        verify_measurement(project, root, page, &saved, &QaPolicy::builtin()?)?
    };
    // Only share pixels from this measurement under this lock. Publication and
    // unchanged color pages have no in-memory render to reuse.
    let current = match measured {
        Some(current) => current,
        None => Current::load(project, root, page)?,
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
) -> ColorizerResult<(QaReport, Sha256Digest)> {
    let (saved, digest) =
        saved_qa(root, &page.page_id)?.ok_or_else(|| missing_report(&page.page_id))?;
    if saved.repair_policy.is_some() {
        let floor = inspect_page(project, root, page, builtin)?;
        if !floor.clears_hard_gates() {
            return Ok((floor, digest));
        }
    }
    let _ = verify_measurement(project, root, page, &saved, builtin)?;
    Ok((saved.report, digest))
}

pub(crate) fn inspect_page(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    policy: &QaPolicy,
) -> ColorizerResult<QaReport> {
    Ok(measure(project, root, page, policy)?.0)
}

fn measure(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    policy: &QaPolicy,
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
    if let Err(error) = evidence::source_digests(root, page) {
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
                    "protected, uncertain, or unauthorized pixels changed",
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
        Ok(edit) => {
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

fn evaluate(
    qa: &mut QaReport,
    source: &CanonicalImage,
    output: &CanonicalImage,
    edit: &EditInputs,
    policy: &QaPolicy,
) -> ColorizerResult<()> {
    let masks = &edit.masks;
    for finding in &edit.regions.findings {
        let mut finding = finding.clone();
        finding.severity = FindingSeverity::HardFail;
        qa.hard_gate_failures.push(finding);
    }
    let t = &policy.thresholds;
    let thresholds = CorrespondenceThresholds {
        region_delta_e: t.max_palette_oklab_distance.value as f32,
        maximum_energy_drift: t.max_screentone_energy_drift_ratio.value as f32,
        ..CorrespondenceThresholds::default()
    };
    let plan = RegionColorPlan {
        regions: edit.regions.colors(edit.scene_lighting.as_ref()),
    };
    let metrics = check_spatial_correspondence(source, output, masks, &plan, &thresholds)
        .map_err(|error| invalid(error.to_string()))?;
    let width = masks.width as usize;
    let mut inspected_edges = 0u64;
    let mut bleed_checked = 0u64;
    let mut bleed = 0u64;
    let mut worst_ink = 1.0f64;
    let palette = &edit.palette;
    let declared: BTreeMap<_, _> = edit.regions.regions.iter().map(|r| (r.label, r)).collect();
    let mut visible = BTreeSet::new();
    let mut unknown_regions = false;
    let mut style_outside = false;
    let [low_sat, high_sat] = edit.style.saturation_range;
    let factors = plan
        .regions
        .iter()
        .map(|(&id, color)| {
            color
                .factor()
                .map(|factor| (id, factor))
                .map_err(|error| invalid(error.to_string()))
        })
        .collect::<ColorizerResult<BTreeMap<_, _>>>()?;
    let baseline = |i, rgb, luminance| permitted_luminance(masks, &factors, i, rgb, luminance);
    for (i, &label) in masks.r.iter().enumerate() {
        let protected = masks.protected(i);
        if !protected && masks.a[i] != 0 && label != 0 {
            visible.insert(label);
            unknown_regions |= !declared.contains_key(&label);
        }
        let input = source.linear_rgb(i);
        let pixel = output.linear_rgb(i);
        let luminance = relative_luminance(input);
        if masks.a[i] != 0 && plan.regions.contains_key(&label) && luminance > 0.10 {
            let max = pixel.into_iter().fold(0.0, f32::max);
            let min = pixel.into_iter().fold(1.0, f32::min);
            let saturation = if max == 0.0 { 0.0 } else { (max - min) / max };
            style_outside |= saturation + 0.005 < low_sat || saturation - 0.005 > high_sat;
        }
        if !protected && !plan.regions.contains_key(&label) {
            bleed_checked += 1;
            bleed += u64::from(source.pixel_bytes(i) != output.pixel_bytes(i));
        }
        for j in [
            ((i % width + 1) < width).then_some(i + 1),
            (i + width < masks.r.len()).then_some(i + width),
        ]
        .into_iter()
        .flatten()
        {
            if !protected
                && !masks.protected(j)
                && masks.a[i] != 0
                && masks.a[j] != 0
                && masks.r[j] == label
            {
                inspected_edges += 1;
            }
            let input_j = source.linear_rgb(j);
            let source_j = relative_luminance(input_j);
            let high = source_j.max(luminance);
            let low = source_j.min(luminance);
            if low <= thresholds.ink_luminance && high - low >= 0.10 {
                let output_y = relative_luminance(pixel);
                let output_j = relative_luminance(output.linear_rgb(j));
                let contrast = (output_j - output_y) * (source_j - luminance).signum();
                let permitted =
                    (baseline(i, input, luminance) - baseline(j, input_j, source_j)).abs();
                let floor = ((low + 0.05)
                    * (ComposeOptions::default().min_ink_visibility_contrast - 1.0))
                    .min(high - low);
                worst_ink = worst_ink.min(f64::from(contrast.max(0.0) / permitted.max(floor)));
            }
        }
    }
    let edge_ratio = ratio(metrics.novel_chromatic_edges, inspected_edges);
    let bleed_ratio = ratio(bleed, bleed_checked);
    for (code, value, limit, failed, message) in [
        (
            Code::NewChromaContour,
            edge_ratio,
            t.max_novel_chroma_edge_ratio.value,
            edge_ratio > t.max_novel_chroma_edge_ratio.value,
            "new chromatic edges do not follow source contours",
        ),
        (
            Code::ColorBleed,
            bleed_ratio,
            t.max_color_bleed_outside_region_ratio.value,
            bleed_ratio > t.max_color_bleed_outside_region_ratio.value,
            "color changed outside its assigned regions",
        ),
        (
            Code::InkDetailLost,
            worst_ink,
            t.min_ink_contrast_visibility_ratio.value,
            worst_ink < t.min_ink_contrast_visibility_ratio.value || metrics.ink_detail_losses != 0,
            "ink contrast fell below the visibility limit",
        ),
        (
            Code::ScreentoneChanged,
            f64::from(metrics.screentone_energy_drift),
            t.max_screentone_energy_drift_ratio.value,
            metrics.screentone_drift_exceeded,
            "screentone energy drift exceeds the policy",
        ),
    ] {
        if failed {
            hard(qa, code, None, message, Some((value, limit)));
        }
    }
    if metrics.region_color_outliers != 0 {
        hard(
            qa,
            Code::PaletteDrift,
            None,
            format!(
                "{} pixels exceed the OKLab palette distance limit",
                metrics.region_color_outliers
            ),
            None,
        );
    }
    if metrics.structure_edge_mismatches != 0 {
        hard(
            qa,
            Code::CropAlignmentFailed,
            None,
            "output edges or local tonal contrast differ from the aligned source",
            None,
        );
    }
    if style_outside {
        hard(
            qa,
            Code::StyleDrift,
            None,
            "render saturation is outside the locked style range",
            None,
        );
    }
    let empty_required = !edit.regions.regions.iter().any(|r| r.required);
    if empty_required || unknown_regions {
        hard(
            qa,
            Code::RegionUnresolved,
            None,
            "mandatory artwork or editable region labels are unaccounted for",
            None,
        );
    }
    for region in &edit.regions.regions {
        let id = RegionId::new(region.label.to_string())?;
        if region.required
            && (!region.resolved || region.srgb.is_none() || !visible.contains(&region.label))
        {
            hard(
                qa,
                Code::RegionUnresolved,
                Some(id.clone()),
                "mandatory art region is unresolved or hidden by protection",
                None,
            );
        }
        match (&region.character_id, &region.state_id, &region.swatch_key) {
            (None, None, None) => (),
            (Some(character), Some(state), Some(key)) => {
                let locked = palette
                    .characters
                    .iter()
                    .find(|row| &row.character_id == character && &row.state_id == state)
                    .and_then(|row| row.swatches.get(key));
                match locked {
                    Some(swatch)
                        if swatch.status == ReviewStatus::Approved
                            && Some(swatch.srgb) == region.srgb => {}
                    _ => hard(
                        qa,
                        Code::WrongCharacterState,
                        Some(id),
                        "region does not match an approved character-state swatch",
                        None,
                    ),
                }
            }
            _ => hard(
                qa,
                Code::WrongCharacterState,
                Some(id),
                "region character, state, and swatch must be recorded together",
                None,
            ),
        }
    }
    for bounds in &edit.regions.bubble_bounds {
        if pixels(*bounds, masks).any(|i| masks.p[i] == 0) {
            hard(
                qa,
                Code::BubbleMaskIncomplete,
                None,
                "detected bubble is not completely protected",
                None,
            );
        }
    }
    for bounds in &edit.regions.text_bounds {
        if pixels(*bounds, masks).any(|i| source.pixel_bytes(i) != output.pixel_bytes(i)) {
            hard(
                qa,
                Code::TextOrSfxTinted,
                None,
                "detected text or sound-effect pixels changed",
                None,
            );
        }
    }
    Ok(())
}

fn permitted_luminance(
    masks: &MaskBuffers,
    factors: &BTreeMap<u16, [f32; 3]>,
    i: usize,
    rgb: [f32; 3],
    source: f32,
) -> f32 {
    if masks.protected(i) || source <= ComposeOptions::default().preserve_black_ink_threshold {
        return source;
    }
    let Some(factor) = factors.get(&masks.r[i]) else {
        return source;
    };
    let target = relative_luminance(std::array::from_fn(|channel| {
        rgb[channel] * factor[channel]
    }));
    source + (target - source) * (f32::from(masks.a[i]) / 255.0)
}

fn pixels([x, y, w, h]: [u32; 4], masks: &MaskBuffers) -> impl Iterator<Item = usize> {
    let width = masks.width as usize;
    (y..y + h).flat_map(move |row| (x..x + w).map(move |col| row as usize * width + col as usize))
}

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
