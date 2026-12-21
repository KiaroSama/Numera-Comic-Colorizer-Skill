use crate::{Result, emit, local, read_json, verify};
use colorizer_io::{
    ExportFormat, ExportSpec, ImportOptions, InputSpec, export_project, import_project,
    verify_package,
};
use colorizer_ir::{
    ColorLayer, ColorMode, IngestOutcome, JobState, Project, RenderJobRequest, RenderJobResult,
    Sha256Digest, WorkRoot,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Device {
    Auto,
    Gpu,
    Cpu,
}

#[derive(Deserialize)]
struct Matrix {
    schema_version: u32,
    cases: Vec<Case>,
}
#[derive(Deserialize, Serialize)]
struct Case {
    id: String,
    scenario: String,
    expected: String,
}
#[derive(Serialize)]
struct Evidence {
    #[serde(flatten)]
    case: Case,
    status: &'static str,
    evidence: String,
}

fn require(condition: bool, message: &str) -> Result<()> {
    if !condition {
        return Err(message.to_owned().into());
    }
    Ok(())
}

mod fixture;
mod installer;
mod parity;

fn io_case() -> Result<String> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("comic café");
    fs::create_dir(&dir)?;
    let cover = dir.join("page 2.png");
    image::RgbImage::from_pixel(6, 4, image::Rgb([200, 20, 80])).save(&cover)?;
    image::RgbImage::from_fn(4, 6, |x, y| {
        let gray = if x == 0 || y == 0 { 0 } else { 245 };
        image::Rgb([gray; 3])
    })
    .save(dir.join("page 10.png"))?;
    let before = Sha256Digest::from_file(&cover)?;
    let root = WorkRoot::create(temp.path().join("chapter café"))?;
    let project = import_project(
        &InputSpec::Folder(dir.clone()),
        &ImportOptions::default(),
        &root,
    )?;
    let first = &project.pages[0];
    require(
        first.display_name == "page 2.png"
            && first.is_spread
            && first.classification == colorizer_ir::PageClassification::Colored
            && first.original_sha256 == before
            && Sha256Digest::from_file(&cover)? == before,
        "source order, classification, or original digest changed",
    )?;
    require(
        !colorizer_review::publication_gate(&project, &root)?.allowed,
        "publication gate allowed the unfinished project",
    )?;
    let blocked = ExportSpec {
        quality: colorizer_io::ExportQuality::Lossless,
        format: ExportFormat::PngDir,
        path: temp.path().join("blocked"),
    };
    require(
        export_project(&project, &root, &blocked).is_err() && !blocked.path.exists(),
        "unreviewed raster was promoted",
    )?;
    let staging = temp.path().join("offline-fixture");
    colorizer_host::generate_exchange_examples(&staging)?;
    let (project, evidence) =
        fixture::review_edited_page(&root, project, 1, &staging, None, Some([200, 150, 100]))?;
    let identity_root = WorkRoot::create(temp.path().join("identity-control"))?;
    let identity_project = import_project(
        &InputSpec::Folder(dir),
        &ImportOptions::default(),
        &identity_root,
    )?;
    let (identity_project, _) =
        fixture::review_edited_page(&identity_root, identity_project, 1, &staging, None, None)?;
    let edited = &project.pages[1];
    let source = root.resolve(&edited.canonical_relpath)?;
    let rendered = root.resolve(&evidence.rendered_relpath)?;
    let original_digest = Sha256Digest::from_file(root.resolve(&edited.original_relpath)?)?;
    let canonical_digest = Sha256Digest::from_file(&source)?;
    let actual = image::open(&rendered)?.to_rgba8();
    let canonical = image::open(&source)?.to_rgba8();
    require(
        actual.get_pixel(1, 1) != canonical.get_pixel(1, 1)
            && actual.get_pixel(0, 1) == canonical.get_pixel(0, 1)
            && actual.dimensions() == canonical.dimensions(),
        "composed render does not differ from the source at the expected interior sample",
    )?;
    for (format, name) in [
        (ExportFormat::PngDir, "png"),
        (ExportFormat::Cbz, "pages.cbz"),
        (ExportFormat::Pdf, "pages.pdf"),
    ] {
        let path = temp.path().join(name);
        export_project(
            &project,
            &root,
            &ExportSpec {
                quality: colorizer_io::ExportQuality::Lossless,
                format,
                path: path.clone(),
            },
        )?;
        require(
            verify_package(&project, &root, &path)?.page_count == 2,
            "package lost a page",
        )?;
        let substituted = temp.path().join(format!("source-{name}"));
        export_project(
            &identity_project,
            &identity_root,
            &ExportSpec {
                quality: colorizer_io::ExportQuality::Lossless,
                format,
                path: substituted.clone(),
            },
        )?;
        require(
            verify_package(&identity_project, &identity_root, &substituted).is_ok()
                && verify_package(&project, &root, &substituted).is_err(),
            "verified source-only substitute passed the edited package expectation",
        )?;
        let verify_export = ExportSpec {
            quality: colorizer_io::ExportQuality::Lossless,
            format,
            path: path.clone(),
        };
        let accepted = if format == ExportFormat::PngDir {
            Sha256Digest::from_file(path.join("page-00002.png"))?
        } else {
            Sha256Digest::from_file(&path)?
        };
        for _ in 0..2 {
            require(
                export_project(&project, &root, &verify_export).is_err()
                    && verify_package(&project, &root, &path).is_ok()
                    && accepted
                        == Sha256Digest::from_file(if format == ExportFormat::PngDir {
                            path.join("page-00002.png")
                        } else {
                            path.clone()
                        })?,
                "retry changed an already promoted export",
            )?;
        }
        if format == ExportFormat::PngDir {
            require(
                Sha256Digest::from_file(path.join("page-00001.png"))? == before,
                "colored cover was reencoded",
            )?;
            let output = path.join("page-00002.png");
            require(
                image::open(&output)?.to_rgba8() == actual,
                "PNG export differs from the composed render",
            )?;
            fs::copy(&source, &output)?;
            require(
                verify_package(&project, &root, &path).is_err(),
                "PNG verifier accepted uncolored source substitution",
            )?;
        }
        require(
            Sha256Digest::from_file(root.resolve(&edited.original_relpath)?)? == original_digest
                && Sha256Digest::from_file(&source)? == canonical_digest,
            "export altered the original or canonical source",
        )?;
    }
    Ok("Synthetic colored cover and composed color layer re-opened as PNG, CBZ, and PDF; changed interior, protected edge, source order, spread dimensions, exact pixels, and original cover bytes verified.".into())
}

fn paths_case() -> Result<String> {
    let temp = tempfile::tempdir()?;
    let from = temp.path().join("source cafe\u{301} فارسی");
    let to = temp.path().join("received 日本語");
    fs::create_dir(&from)?;
    fs::create_dir(&to)?;
    let from = from.canonicalize()?;
    let to = to.canonicalize()?;
    let relative = "comic café.png";
    image::RgbImage::from_pixel(3, 2, image::Rgb([10, 80, 220])).save(from.join(relative))?;
    let expected = Sha256Digest::from_file(local(&from, relative)?)?;
    require(
        local(&to, relative).is_err(),
        "missing transfer was accepted",
    )?;
    fs::copy(local(&from, relative)?, to.join(relative))?;
    let received = local(&to, relative)?;
    require(
        received != local(&from, relative)?
            && Sha256Digest::from_file(&received)? == expected
            && local(&to, "../source cafe\u{301} فارسی/comic café.png").is_err(),
        "relative artifact transfer escaped its destination or differed from the source",
    )?;
    image::RgbImage::from_pixel(3, 2, image::Rgb([220, 80, 10])).save(&received)?;
    require(
        Sha256Digest::from_file(&received)? != expected,
        "changed transfer retained its expected digest",
    )?;
    Ok(format!(
        "{} local Unicode and combining-character paths transferred byte-exactly between distinct roots; missing, traversal and changed files were detected. WSL and remote transfer are unverified.",
        std::env::consts::OS
    ))
}

fn exchange_case(root: &Path, replay: bool) -> Result<String> {
    verify::exchange(root)?;
    let temp = tempfile::tempdir()?;
    colorizer_host::example_gen::generate_exchange_examples(temp.path())?;
    let work = WorkRoot::open(temp.path())?;
    let unknown: RenderJobResult = read_json(&temp.path().join("outcome_unknown.json"))?;
    let result: RenderJobResult = read_json(&temp.path().join("result.json"))?;
    let history = work
        .path()
        .join(format!("jobs/{}.attempts.json", result.render_job_id));
    if replay {
        let IngestOutcome::CandidateReady(first) = colorizer_host::ingest_result(&work, &result)?
        else {
            return Err("initial original ingestion failed".into());
        };
        let active = work
            .path()
            .join(format!("jobs/{}.candidate.json", result.render_job_id));
        let receipt = work.path().join(format!(
            "jobs/{}.{}.candidate.json",
            result.render_job_id, result.attempt_id
        ));
        let snapshot = [fs::read(&active)?, fs::read(&receipt)?, fs::read(&history)?];
        let again = colorizer_host::ingest_result(&work, &result)?;
        require(
            matches!(again, IngestOutcome::CandidateReady(ref candidate) if *candidate == first),
            "identical result did not return the same candidate",
        )?;
        let mut changed = result.clone();
        let artifact = changed
            .artifacts
            .first_mut()
            .ok_or("missing fixture original")?;
        artifact.relpath = colorizer_ir::RelativeWorkPath::new("candidates/changed.png")?;
        let path = work.resolve(&artifact.relpath)?;
        let original = image::open(work.resolve(&first.artifact.relpath)?)?;
        let mut changed_image = original.to_rgb8();
        changed_image.put_pixel(2, 2, image::Rgb([10, 190, 22]));
        changed_image.save(&path)?;
        artifact.sha256 = Some(Sha256Digest::from_file(&path)?);
        require(
            matches!(
                colorizer_host::ingest_result(&work, &changed)?,
                IngestOutcome::Quarantined { .. }
            ) && [fs::read(&active)?, fs::read(&receipt)?, fs::read(&history)?] == snapshot
                && Sha256Digest::from_file(work.resolve(&first.artifact.relpath)?)? == first.sha256,
            "a conflicting replay replaced the verified original or attempt receipt",
        )?;
        return Ok("Identical replay retained the original candidate and attempt bytes; a different valid image was quarantined without replacement.".into());
    }
    require(
        matches!(
            colorizer_host::ingest_result(&work, &unknown)?,
            IngestOutcome::StateUpdated
        ),
        "unknown attempt created an artifact",
    )?;
    let mut thumbnail = result.clone();
    for artifact in &mut thumbnail.artifacts {
        artifact.is_original = false;
    }
    require(
        matches!(
            colorizer_host::ingest_result(&work, &thumbnail)?,
            IngestOutcome::Quarantined { .. }
        ),
        "thumbnail was accepted as an original",
    )?;
    let prior: Vec<colorizer_ir::RenderAttempt> = read_json(&history)?;
    require(
        matches!(
            colorizer_host::ingest_result(&work, &result)?,
            IngestOutcome::CandidateReady(_)
        ) && read_json::<Vec<colorizer_ir::RenderAttempt>>(&history)?.len() == prior.len(),
        "late original did not resolve the same unknown attempt",
    )?;
    require(
        JobState::OutcomeUnknown
            .validate_transition(JobState::AwaitingHostRender)
            .is_err(),
        "unknown attempt permits resubmission",
    )?;
    let cancelled_fixture = tempfile::tempdir()?;
    colorizer_host::generate_exchange_examples(cancelled_fixture.path())?;
    let work = WorkRoot::open(cancelled_fixture.path())?;
    let mut cancelled: RenderJobResult =
        read_json(&cancelled_fixture.path().join("outcome_unknown.json"))?;
    let late: RenderJobResult = read_json(&cancelled_fixture.path().join("result.json"))?;
    colorizer_host::ingest_result(&work, &cancelled)?;
    cancelled.outcome = colorizer_ir::ResultOutcome::Cancelled;
    require(
        matches!(
            colorizer_host::ingest_result(&work, &cancelled)?,
            IngestOutcome::StateUpdated
        ),
        "unknown attempt did not reconcile cancellation",
    )?;
    let history = work
        .path()
        .join(format!("jobs/{}.attempts.json", late.render_job_id));
    let closed = fs::read(&history)?;
    require(
        matches!(
            colorizer_host::ingest_result(&work, &late)?,
            IngestOutcome::Quarantined { .. }
        ) && fs::read(&history)? == closed,
        "late completion replaced a terminal cancellation",
    )?;
    Ok("Unknown attempt blocked resubmission and resolved with local original bytes; cancellation remained terminal despite a late result.".into())
}

#[derive(Deserialize)]
struct LiveBundle {
    project_dir: String,
    artifacts: Vec<LiveArtifact>,
    package: String,
}
#[derive(Deserialize)]
struct LiveArtifact {
    path: String,
    sha256: Sha256Digest,
    width: u32,
    height: u32,
}

const LOCAL_EXPORT: &str =
    "Rendered digests, dimensions, preservation QA, review and final package verified locally.";
const HOST_ATTESTED: &str = "Verified source-bound original ingestion. External provider execution is host-attested and is not independently authenticated.";

#[derive(Serialize)]
struct LiveEvidence {
    status: &'static str,
    local_export: &'static str,
    host_ingestion: &'static str,
    provider_attribution: &'static str,
    evidence: String,
}

fn host_ingestion(
    root: &WorkRoot,
    approval: &colorizer_review::PublicationApproval<'_>,
) -> Result<()> {
    let project = approval.project();
    for entry in fs::read_dir(local(root.path(), "jobs")?)? {
        let name = entry?.file_name();
        if let Some(name) = name.to_str().filter(|name| name.ends_with(".json"))
            && let Ok(file) = local(root.path(), &format!("jobs/{name}"))
            && let Ok(job) = read_json::<RenderJobRequest>(&file)
            && (name == format!("{}.json", job.render_job_id)
                || name == format!("{}.request.json", job.render_job_id))
            && verify_host_page(root, project, &job).is_ok()
        {
            return Ok(());
        }
    }
    Err("no successful, current host original receipt matches a rendered page".into())
}

fn verify_host_page(root: &WorkRoot, project: &Project, job: &RenderJobRequest) -> Result<()> {
    let page = project
        .pages
        .iter()
        .find(|page| page.page_id == job.page_id)
        .ok_or("unknown host job page")?;
    require(
        Sha256Digest::from_bounded_file(
            root.resolve(&page.original_relpath)?,
            page.original_byte_limit(),
        )? == page.original_sha256
            && Sha256Digest::from_bounded_file(
                root.resolve(&page.canonical_relpath)?,
                colorizer_ir::Page::MAX_PNG_BYTES,
            )? == page.canonical_sha256,
        "host page source digests changed",
    )?;
    // This checks the persisted render and current scoped palette before a historical layer revision is used.
    let (evidence, _, _) = colorizer_review::verify_render_evidence(project, root, page)?;
    let layer: ColorLayer = read_json(&local(
        root.path(),
        &format!("layers/{}.json", page.page_id),
    )?)?;
    let mut context = project.clone();
    context.color_bible_rev = Some(layer.palette_rev);
    let receipt = colorizer_host::verify_render_ingestion(root, &context, job)?;
    require(
        job.mode == ColorMode::SmoothField
            && job.mode == layer.mode
            && job.crop_rect == [0, 0, page.width, page.height]
            && job.source_dims == [page.width, page.height]
            && job.expected_role != colorizer_ir::ArtifactRole::PaletteSheet
            && [job.mask_rev, job.palette_rev, job.style_rev, job.scene_rev]
                == [
                    layer.mask_rev,
                    layer.palette_rev,
                    layer.style_rev,
                    layer.scene_rev,
                ]
            && evidence.page_id == page.page_id
            && Some(evidence.rendered_rev) == page.rendered_rev
            && evidence.layer_sha256 == layer.layer_sha256
            && evidence.verified_original
            && evidence
                .source_render_job_id
                .as_ref()
                .is_none_or(|id| id == &job.render_job_id)
            && evidence
                .source_attempt_id
                .as_ref()
                .is_none_or(|id| id == &receipt.attempt_id)
            && evidence.source_candidate_relpath == Some(receipt.artifact.relpath)
            && evidence.source_candidate_sha256 == Some(receipt.sha256),
        "host original does not match current render evidence",
    )
}

fn live(path: &Path) -> Result<LiveEvidence> {
    let path = path.canonicalize()?;
    let bundle: LiveBundle = read_json(&path)?;
    let base = path.parent().ok_or("live bundle has no parent")?;
    let root = WorkRoot::open(local(base, &bundle.project_dir)?)
        .map_err(|error| format!("project_dir must contain a real work/ directory: {error}"))?;
    let approval = colorizer_review::PublicationApproval::acquire(&root, None)?;
    let project = approval.project();
    let rendered: std::collections::BTreeSet<_> = project
        .pages
        .iter()
        .filter(|p| p.rendered_rev.is_some())
        .map(|p| format!("rendered/{}.png", p.page_id))
        .collect();
    require(
        !rendered.is_empty() && bundle.artifacts.len() == rendered.len(),
        "live bundle must bind every rendered page",
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for a in bundle.artifacts {
        require(
            rendered.contains(&a.path) && seen.insert(a.path.clone()),
            "live artifact is not a unique rendered page",
        )?;
        let p = local(root.path(), &a.path)?;
        require(
            Sha256Digest::from_file(&p)? == a.sha256
                && image::image_dimensions(&p)? == (a.width, a.height),
            "live artifact digest or dimensions differ",
        )?;
    }
    verify_package(project, &root, &local(base, &bundle.package)?)?;
    let (status, host_ingestion, provider_attribution, detail) =
        match host_ingestion(&root, &approval) {
            Ok(()) => (
                "pass",
                "host_attested_ingestion",
                "host_attested_not_authenticated",
                HOST_ATTESTED.into(),
            ),
            Err(error) => (
                "pending_live_host",
                "insufficient_host_evidence",
                "not_established",
                format!("Host ingestion evidence is insufficient: {error}"),
            ),
        };
    approval.check_current()?;
    Ok(LiveEvidence {
        status,
        local_export: "pass",
        host_ingestion,
        provider_attribution,
        evidence: format!("{LOCAL_EXPORT} {detail}"),
    })
}

pub(crate) fn verify_live(path: &Path) -> Result<()> {
    let report = live(path)?;
    emit(&report, None)?;
    require(
        report.status == "pass",
        "A22 needs a verified host original",
    )
}

pub(crate) fn run(
    root: &Path,
    live_path: Option<&Path>,
    out: Option<&Path>,
    device: Device,
) -> Result<()> {
    let matrix: Matrix = read_json(&root.join("tests/fixtures/manifest.json"))?;
    require(
        matrix.schema_version == 1
            && matrix
                .cases
                .iter()
                .map(|c| c.id.clone())
                .eq((1..=39).map(|i| format!("A{i:02}"))),
        "acceptance matrix does not contain A01 through A39 in order",
    )?;
    let io = io_case();
    let exchange = exchange_case(root, false);
    let replay = exchange_case(root, true);
    let install = installer::verify_in_isolation(root);
    let raster = parity::raster_case(device);
    let live = live_path.map(live);
    let mut evidence = Vec::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    for case in matrix.cases {
        let number: u32 = case.id[1..].parse()?;
        let (status, details) = if let Some(result) = crate::eval_cases::run(number, root)
            .or_else(|| crate::eval_cases_domain::run(number))
            .or_else(|| crate::eval_cases_review::run(number))
        {
            evidence_for(&result)
        } else {
            match number {
                1 | 33 => evidence_for(&io),
                34 => evidence_for(&paths_case()),
                24 => evidence_for(&exchange),
                25 => evidence_for(&replay),
                36 => {
                    if io.is_ok() && exchange.is_ok() && replay.is_ok() {
                        ("pass", "Local offline fixtures exercised import, host exchange, composition, synthetic review and verified export; network isolation requires a hosted attestation.".into())
                    } else {
                        ("fail", "One or more offline workflow stages failed.".into())
                    }
                }
                35 => evidence_for(&install),
                13..=16 => evidence_for(&parity::tone_case(number)),
                26 => evidence_for(&parity::fallback_case()),
                27 => raster_evidence(&raster, true),
                28 => {
                    let recovery = crate::eval_cases_domain::recovery();
                    match (io.as_ref(), recovery) {
                        (Ok(_), Ok(mut detail)) => {
                            detail.push_str(" Export refused before approval and preserved already promoted output across repeated retries.");
                            ("pass", detail)
                        }
                        (Err(error), _) => {
                            ("fail", format!("Export boundary check failed: {error}"))
                        }
                        (_, Err(error)) => ("fail", error.to_string()),
                    }
                }
                22 => match evidence_for(&exchange) {
                    ("pass", details) => live_case(details, live.as_ref()),
                    failed => failed,
                },
                _ => (
                    "not_exercised",
                    "No complete executable fixture for this scenario is wired into xtask.".into(),
                ),
            }
        };
        if status == "fail" {
            eprintln!("{}: {details}", case.id);
        }
        *counts.entry(status).or_default() += 1;
        evidence.push(Evidence {
            case,
            status,
            evidence: details,
        });
    }
    let case_failure = evidence
        .iter()
        .any(|row| !accepted_status(&row.case.id, row.status));
    let live_status = live.as_ref().map(|result| match result {
        Ok(report) => json!(report),
        Err(error) => json!({"status":"fail","local_export":"fail","evidence":error.to_string()}),
    });
    let parity = raster.as_ref().ok();
    emit(
        &json!({
            "counts": counts,
            "cases": evidence,
            "live": live_status,
            "physical_gpu": parity.is_some_and(parity::Parity::confirmed),
            "parity": parity.map(parity::Parity::report),
        }),
        out,
    )?;
    require(
        [
            !case_failure,
            io.is_ok(),
            exchange.is_ok(),
            install.is_ok(),
            raster.is_ok(),
            live.as_ref().is_none_or(Result::is_ok),
        ]
        .into_iter()
        .all(|v| v),
        "one or more executable evaluations failed",
    )
}

fn accepted_status(id: &str, status: &str) -> bool {
    status == "pass"
        || matches!(
            (id, status),
            ("A22", "pending_live_host") | ("A27", "pending_hardware")
        )
}

fn live_case(mut detail: String, live: Option<&Result<LiveEvidence>>) -> (&'static str, String) {
    detail.push(' ');
    match live {
        Some(Ok(report)) => {
            detail.push_str(&report.evidence);
            (report.status, detail)
        }
        Some(Err(error)) => {
            detail.push_str(&format!("Live validation failed: {error}"));
            ("fail", detail)
        }
        None => {
            detail.push_str(
                "Offline thumbnail quarantine passed; host ingestion evidence is pending.",
            );
            ("pending_live_host", detail)
        }
    }
}

fn evidence_for(result: &Result<String>) -> (&'static str, String) {
    match result {
        Ok(s) => ("pass", s.clone()),
        Err(e) => ("fail", e.to_string()),
    }
}
fn raster_evidence(
    result: &Result<parity::Parity>,
    needs_hardware: bool,
) -> (&'static str, String) {
    match result {
        Ok(proof) if needs_hardware && !proof.confirmed() => {
            ("pending_hardware", proof.details.clone())
        }
        Ok(proof) => ("pass", proof.details.clone()),
        Err(e) => ("fail", e.to_string()),
    }
}

#[cfg(test)]
mod tests;
