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
    let project = import_project(&InputSpec::Folder(dir), &ImportOptions::default(), &root)?;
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
    let (project, _) = fixture::review_edited_page(&root, project, 1, &staging, None)?;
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
        if format == ExportFormat::PngDir {
            require(
                Sha256Digest::from_file(path.join("page-00001.png"))? == before,
                "colored cover was reencoded",
            )?;
        }
    }
    Ok("Synthetic colored and monochrome pages re-opened as PNG, CBZ, and PDF; source order, spread dimensions, exact pixels, and original cover bytes verified.".into())
}

fn exchange_case(root: &Path) -> Result<String> {
    verify::exchange(root)?;
    let temp = tempfile::tempdir()?;
    colorizer_host::example_gen::generate_exchange_examples(temp.path())?;
    let work = WorkRoot::open(temp.path())?;
    let unknown: RenderJobResult = read_json(&temp.path().join("outcome_unknown.json"))?;
    let result: RenderJobResult = read_json(&temp.path().join("result.json"))?;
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
    let first = colorizer_host::ingest_result(&work, &result)?;
    let again = colorizer_host::ingest_result(&work, &result)?;
    require(
        matches!(first, IngestOutcome::CandidateReady(_))
            && matches!(again, IngestOutcome::CandidateReady(_)),
        "valid candidate or replay did not resolve",
    )?;
    require(
        JobState::OutcomeUnknown
            .validate_transition(JobState::AwaitingHostRender)
            .is_err(),
        "unknown attempt permits resubmission",
    )?;
    Ok("Provider-free fixture resolved the same unknown attempt with local original bytes, then ingested the identical result again.".into())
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
    let receipt = colorizer_host::verify_render_ingestion(root, project, job)?;
    let page = project
        .pages
        .iter()
        .find(|page| page.page_id == job.page_id)
        .ok_or("unknown host job page")?;
    let evidence: colorizer_review::RenderEvidence = read_json(&local(
        root.path(),
        &format!("rendered/{}.evidence.json", page.page_id),
    )?)?;
    let layer: ColorLayer = read_json(&local(
        root.path(),
        &format!("layers/{}.json", page.page_id),
    )?)?;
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
    let exchange = exchange_case(root);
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
                1 | 33 | 34 | 37 => evidence_for(&io),
                24 | 25 | 36 => evidence_for(&exchange),
                35 => evidence_for(&install),
                13..=16 | 26 => raster_evidence(&raster, false),
                27 => raster_evidence(&raster, true),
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
mod tests {
    #[test]
    fn only_live_host_and_physical_gpu_may_remain_pending() {
        assert!(super::accepted_status("A01", "pass"));
        assert!(super::accepted_status("A22", "pending_live_host"));
        assert!(super::accepted_status("A27", "pending_hardware"));
        for (id, status) in [
            ("A01", "not_exercised"),
            ("A26", "pending_hardware"),
            ("A27", "fail"),
            ("A22", "pending_hardware"),
        ] {
            assert!(!super::accepted_status(id, status));
        }
    }

    use super::fixture::save;
    use super::*;
    use colorizer_ir::{CapabilitySupport, HostCapabilities, ValidatedCandidate};

    enum Exchange {
        Local,
        Original,
        OriginalWithPendingTool,
    }

    fn live_fixture(base: &Path, exchange: Exchange) -> Result<(WorkRoot, RenderJobRequest)> {
        let host = !matches!(exchange, Exchange::Local);
        let staging = base.join("fixture");
        colorizer_host::generate_exchange_examples(&staging)?;
        let fixture = WorkRoot::open(&staging)?;
        let root = if host {
            fixture.clone()
        } else {
            WorkRoot::create(base.join("offline"))?
        };
        let mut project = colorizer_ir::load_project(&fixture)?;
        let job: RenderJobRequest = read_json(&staging.join("request.json"))?;
        let candidate = if host {
            let result = read_json(&staging.join("result.json"))?;
            let IngestOutcome::CandidateReady(candidate) =
                colorizer_host::ingest_result(&root, &result)?
            else {
                return Err("fixture ingestion failed".into());
            };
            Some(candidate)
        } else {
            project.revision = 0;
            let page = &project.pages[0];
            for path in [&page.original_relpath, &page.canonical_relpath] {
                fs::copy(fixture.resolve(path)?, root.resolve(path)?)?;
            }
            None
        };

        if matches!(exchange, Exchange::OriginalWithPendingTool) {
            // Only a request reserved before local approval may remain in flight.
            start_other_tool(&root, &project, &staging, &job)?;
        }
        let (project, evidence) =
            fixture::review_edited_page(&root, project, 0, &staging, candidate.as_ref())?;
        let page = &project.pages[0];
        let spec = ExportSpec {
            format: ExportFormat::Cbz,
            quality: Default::default(),
            path: base.join("fixture.cbz"),
        };
        export_project(&project, &root, &spec)?;
        save(
            base.join("live.json"),
            &json!({
                "project_dir": if host { "fixture" } else { "offline" }, "package": "fixture.cbz",
                "artifacts": [{ "path": evidence.rendered_relpath, "sha256": evidence.rendered_sha256, "width": page.width, "height": page.height }]
            }),
        )?;
        Ok((root, job))
    }

    fn assert_live(base: &Path, expected: &str) -> Result<()> {
        let result = live(&base.join("live.json"));
        assert_eq!(live_case(String::new(), Some(&result)).0, expected);
        assert_eq!(result?.local_export, "pass");
        assert_eq!(
            verify_live(&base.join("live.json")).is_ok(),
            expected == "pass"
        );
        Ok(())
    }

    fn assert_publication_rejected(base: &Path) {
        let result = live(&base.join("live.json"));
        let error = result
            .as_ref()
            .err()
            .expect("invalid host provenance must block publication");
        assert!(
            matches!(
                error.downcast_ref::<colorizer_ir::ColorizerError>(),
                Some(colorizer_ir::ColorizerError::Conflict(reason))
                    if reason.starts_with("publication blocked:") && reason.contains("page-1")
            ),
            "{error}"
        );
        assert_eq!(live_case(String::new(), Some(&result)).0, "fail");
    }

    #[test]
    fn live_manifest_paths_must_stay_under_their_base_directory() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        live_fixture(base, Exchange::Local)?;
        let path = base.join("live.json");
        let valid: serde_json::Value = read_json(&path)?;
        let nested = base.join("evidence");
        fs::create_dir(&nested)?;
        let misplaced = nested.join("live.json");
        let mut bundle = valid.clone();
        bundle["project_dir"] = json!("../offline");
        bundle["package"] = json!("../fixture.cbz");
        save(&misplaced, &bundle)?;
        let result = live(&misplaced);
        let error = result.as_ref().err().expect("project path uses a parent");
        assert!(
            error
                .to_string()
                .contains("invalid relative path: ../offline")
        );

        bundle["project_dir"] = json!("offline");
        save(&path, &bundle)?;
        let result = live(&path);
        let error = result.as_ref().err().expect("package path uses a parent");
        assert!(
            error
                .to_string()
                .contains("invalid relative path: ../fixture.cbz")
        );

        save(&path, &valid)?;
        assert_live(base, "pending_live_host")
    }

    #[test]
    fn local_export_without_host_jobs_does_not_pass_a22() -> Result<()> {
        let temp = tempfile::tempdir()?;
        live_fixture(temp.path(), Exchange::Local)?;
        let path = temp.path().join("live.json");
        let mut bundle: serde_json::Value = read_json(&path)?;
        bundle["project_dir"] = json!("offline/work");
        save(&path, &bundle)?;
        let result = live(&path);
        let error = result.as_ref().err().expect("work/ is inside the project");
        assert!(error.to_string().contains("project_dir"), "{error}");
        assert_eq!(live_case(String::new(), Some(&result)).0, "fail");
        bundle["project_dir"] = json!("offline");
        save(&path, &bundle)?;
        assert_live(temp.path(), "pending_live_host")
    }

    fn start_other_tool(
        root: &WorkRoot,
        project: &Project,
        staging: &Path,
        job: &RenderJobRequest,
    ) -> Result<()> {
        let mut tool_b: HostCapabilities = read_json(&root.path().join("host-capabilities.json"))?;
        tool_b.tool_identity = "tool B".into();
        tool_b.native_mask = CapabilitySupport::Supported;
        let later = colorizer_host::prepare_jobs(
            project,
            root,
            &tool_b,
            &read_json(&staging.join("palette.json"))?,
            &read_json(&staging.join("style.json"))?,
            job.mode,
        )?;
        let later = later.first().ok_or("missing alternate host job")?;
        assert_ne!(later.render_job_id, job.render_job_id);
        colorizer_host::begin_attempt(root, &later.render_job_id, &tool_b)?;
        Ok(())
    }

    #[test]
    fn a22_keeps_passing_after_another_tool_starts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (root, _) = live_fixture(temp.path(), Exchange::OriginalWithPendingTool)?;
        let caps: HostCapabilities = read_json(&root.path().join("host-capabilities.json"))?;
        assert_eq!(caps.tool_identity, "tool B");
        assert_live(temp.path(), "pass")
    }

    #[test]
    fn a22_requires_current_successful_original_ingestion() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (root, job) = live_fixture(temp.path(), Exchange::Original)?;
        assert_live(temp.path(), "pass")?;
        let job_path = |suffix| {
            root.path()
                .join(format!("jobs/{}{suffix}.json", job.render_job_id))
        };
        let [request, attempt, active] = ["", ".attempts", ".candidate"].map(job_path);
        let candidate: ValidatedCandidate = read_json(&active)?;
        let receipt = job_path(&format!(".{}.candidate", candidate.attempt_id));
        fs::remove_file(&active)?;
        assert_live(temp.path(), "pass")?;
        let mut thumbnail = candidate.clone();
        thumbnail.artifact.is_original = false;
        save(&receipt, &thumbnail)?;
        assert_publication_rejected(temp.path());
        save(&receipt, &candidate)?;

        let history: Vec<colorizer_ir::RenderAttempt> = read_json(&attempt)?;
        let mut partial = history.clone();
        partial[0].events.pop();
        partial[0].state = JobState::ArtifactReceived;
        save(&attempt, &partial)?;
        assert_publication_rejected(temp.path());
        save(&attempt, &history)?;

        let bad = [
            (
                "source_sha256",
                json!(Sha256Digest::from_bytes(b"stale source")),
            ),
            ("page_id", json!("wrong-page")),
        ];
        for (key, value) in bad {
            let mut invalid = serde_json::to_value(&job)?;
            invalid[key] = value;
            save(&request, &invalid)?;
            assert_publication_rejected(temp.path());
        }
        Ok(())
    }
}
