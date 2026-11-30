use crate::{Result, emit, local, read_json, verify};
use colorcore_rs::{
    BitDepth, CanonicalImage, ComposeOptions, CpuComputeKernel, MaskBuffers, RegionColor,
    RegionColorPlan, build_region_flat_field, compose_page,
};
use colorizer_gpu::{
    AdapterKind, DevicePreference, MemoryBudget, compute_tile_plan, select_backend,
};
use colorizer_io::{
    ExportFormat, ExportSpec, ImportOptions, InputSpec, export_project, import_project,
    verify_package,
};
use colorizer_ir::{
    ColorLayer, ColorMode, IngestOutcome, JobState, Project, RelativeWorkPath, RenderJobRequest,
    RenderJobResult, Sha256Digest, WorkRoot, load_project, load_project_unlocked,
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

fn io_case() -> Result<String> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("comic café");
    fs::create_dir(&dir)?;
    let cover = dir.join("page 2.png");
    image::RgbImage::from_pixel(6, 4, image::Rgb([200, 20, 80])).save(&cover)?;
    image::RgbImage::from_pixel(4, 6, image::Rgb([245; 3])).save(dir.join("page 10.png"))?;
    let before = Sha256Digest::from_file(&cover)?;
    let root = WorkRoot::create(temp.path().join("chapter café"))?;
    let mut project = import_project(&InputSpec::Folder(dir), &ImportOptions::default(), &root)?;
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
    let page = &mut project.pages[1];
    let render = RelativeWorkPath::new(format!("rendered/{}.png", page.page_id))?;
    fs::copy(
        root.resolve(&page.canonical_relpath)?,
        root.resolve(&render)?,
    )?;
    page.rendered_rev = Some(1);
    let blocked = ExportSpec {
        quality: colorizer_io::ExportQuality::Lossless,
        format: ExportFormat::PngDir,
        path: temp.path().join("blocked"),
    };
    require(
        export_project(&project, &root, &blocked).is_err() && !blocked.path.exists(),
        "unreviewed raster was promoted",
    )?;
    project.pages[1].review_rev = Some(1);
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

fn raster_case(device: Device) -> Result<(String, bool)> {
    let source = CanonicalImage::new(
        4,
        1,
        BitDepth::Rgba8,
        vec![
            0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255, 220, 220, 220, 255,
        ],
    )?;
    let masks = MaskBuffers {
        width: 4,
        height: 1,
        p: vec![1, 1, 0, 0],
        e: vec![0, 0, 1, 0],
        u: vec![0, 0, 0, 1],
        a: vec![0, 0, 255, 0],
        r: vec![0, 0, 1, 0],
    };
    let mut plan = RegionColorPlan::default();
    plan.regions
        .insert(1, RegionColor::from_srgb([200, 35, 60]));
    let field = build_region_flat_field(&masks, &plan)?;
    let cpu = compose_page(
        &source,
        &masks,
        &field,
        &ComposeOptions::default(),
        &CpuComputeKernel,
    )?;
    let preference = match device {
        Device::Auto => DevicePreference::Auto,
        Device::Gpu => DevicePreference::Gpu,
        Device::Cpu => DevicePreference::Cpu,
    };
    let (backend, info) = select_backend(preference, MemoryBudget::default())?;
    let other = compose_page(
        &source,
        &masks,
        &field,
        &ComposeOptions::default(),
        &backend,
    )?;
    require(
        cpu.image.bytes()[..8] == source.bytes()[..8]
            && other.image.bytes()[..8] == source.bytes()[..8]
            && cpu.image.bytes()[12..] == source.bytes()[12..]
            && other.image.bytes()[12..] == source.bytes()[12..]
            && cpu.image.bytes()[8..12] != source.bytes()[8..12],
        "protected samples changed or white interior was not colored",
    )?;
    require(
        cpu.image.bytes()[8..12]
            .iter()
            .zip(&other.image.bytes()[8..12])
            .all(|(&a, &b)| a.abs_diff(b) <= 2),
        "editable output differs by more than two channel values",
    )?;
    require(
        compute_tile_plan(4, 1, 8, MemoryBudget { bytes: 7 }).is_err(),
        "tile budget accepted less than one pixel",
    )?;
    Ok((
        format!(
            "Source samples and editable color verified; backend {} ({:?}); {}.",
            info.backend,
            info.kind,
            info.fallback_reason
                .as_deref()
                .unwrap_or("hardware parity checked")
        ),
        info.kind == AdapterKind::Hardware,
    ))
}

fn install_case(root: &Path) -> Result<String> {
    use colorizer_install::{InstallMode, PluginFormat, apply_install, plan_install};
    let temp = tempfile::tempdir()?;
    let skills = verify::SKILL_FILES
        .map(|path| fs::read(root.join(path)))
        .into_iter()
        .collect::<std::io::Result<Vec<_>>>()?;
    for (index, format) in [
        PluginFormat::AgentPlugins,
        PluginFormat::ClaudeCode,
        PluginFormat::Codex,
        PluginFormat::Cursor,
        PluginFormat::Antigravity,
    ]
    .into_iter()
    .enumerate()
    {
        let target = temp.path().join(format!("host café {index}"));
        fs::create_dir_all(target.join("skills/revayat-comic"))?;
        let marker = target.join("skills/revayat-comic/SKILL.md");
        fs::write(&marker, b"separately owned")?;
        let plan = plan_install(root, &target, format, InstallMode::Install, None, false)?;
        apply_install(&plan)?;
        for (path, expected) in verify::SKILL_FILES.into_iter().zip(&skills) {
            require(
                &fs::read(target.join(path))? == expected,
                "installed skill differs from the packaged skill",
            )?;
        }
        require(
            fs::read(&marker)? == b"separately owned",
            "installer changed unrelated plugin",
        )?;
    }
    Ok(
        "Installed both skills through all five formats in Unicode paths and verified unrelated plugin bytes."
            .into(),
    )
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

fn host_ingestion(root: &WorkRoot, project: &Project) -> Result<()> {
    let _lock = root.lock()?;
    if load_project_unlocked(root)? != *project {
        return Err("project changed during evaluation".into());
    }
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
    let root = WorkRoot::open(local(base, &bundle.project_dir)?)?;
    let project = load_project(&root)?;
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
    let gate = colorizer_review::publication_gate(&project, &root)?;
    require(
        gate.allowed,
        &format!(
            "live QA or review blocked publication: {}",
            gate.blockers.join("; ")
        ),
    )?;
    verify_package(&project, &root, &local(base, &bundle.package)?)?;
    let (status, host_ingestion, provider_attribution, detail) =
        match host_ingestion(&root, &project) {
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
    Ok(LiveEvidence {
        status,
        local_export: "pass",
        host_ingestion,
        provider_attribution,
        evidence: format!("{LOCAL_EXPORT} {detail}"),
    })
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
    let install = install_case(root);
    let raster = raster_case(device);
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
        *counts.entry(status).or_default() += 1;
        evidence.push(Evidence {
            case,
            status,
            evidence: details,
        });
    }
    let case_failure = counts.get("fail").copied().unwrap_or(0) > 0;
    let live_status = live.as_ref().map(|result| match result {
        Ok(report) => json!(report),
        Err(error) => json!({"status":"fail","local_export":"fail","evidence":error.to_string()}),
    });
    emit(
        &json!({"counts":counts,"cases":evidence,"live":live_status}),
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
    result: &Result<(String, bool)>,
    needs_hardware: bool,
) -> (&'static str, String) {
    match result {
        Ok((s, false)) if needs_hardware => ("pending_hardware", s.clone()),
        Ok((s, _)) => ("pass", s.clone()),
        Err(e) => ("fail", e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use colorizer_ir::{
        CapabilitySupport, HostCapabilities, ReviewLedger, ReviewMode, ValidatedCandidate,
        commit_project,
    };
    use colorizer_review::{
        QaPolicy, ReviewPass, build_render_evidence, build_review_pack, check_page, layer_digest,
        record_review, review_entry, write_render_evidence,
    };

    fn save(path: impl AsRef<Path>, value: &impl Serialize) -> Result<()> {
        fs::write(path, serde_json::to_vec(value)?)?;
        Ok(())
    }

    fn live_fixture(base: &Path, host: bool) -> Result<(WorkRoot, RenderJobRequest, Project)> {
        let staging = base.join("fixture");
        colorizer_host::generate_exchange_examples(&staging)?;
        let fixture = WorkRoot::open(&staging)?;
        let root = if host {
            fixture.clone()
        } else {
            WorkRoot::create(base.join("offline"))?
        };
        let mut project = load_project(&fixture)?;
        let before_review = project.clone();
        let job = read_json(&staging.join("request.json"))?;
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

        let rev = project.revision + 1;
        project.scene_context_rev = Some(0);
        let page = &mut project.pages[0];
        page.layer_rev = Some(rev);
        page.rendered_rev = Some(rev);
        page.review_rev = Some(rev);
        let id = page.page_id.clone();
        let (w, h) = (page.width, page.height);
        let pixels = (w * h) as usize;
        let labels: Vec<u16> = (0..w * h)
            .map(|i| u16::from(i % w != 0 && i / w != 0))
            .collect();
        let e: Vec<u8> = labels.iter().map(|&label| label as u8 * 255).collect();
        let p = e.iter().map(|&v| 255 - v).collect::<Vec<_>>();
        let zero = vec![0; pixels];
        for (name, values) in [("p", &p), ("e", &e), ("u", &zero), ("a", &e)] {
            image::GrayImage::from_raw(w, h, values.clone())
                .unwrap()
                .save(root.path().join(format!("masks/{name}.png")))?;
        }
        image::ImageBuffer::<image::Luma<u16>, _>::from_raw(w, h, labels.clone())
            .unwrap()
            .save(root.path().join("masks/r.png"))?;
        let mask_hash = colorizer_ir::mask_digest(page, 1, [&p, &e, &zero, &e], &labels, None)?;
        save(
            root.path().join(format!("masks/{id}.json")),
            &json!({
                "schema_version": 1, "page_id": id, "revision": 1, "source_sha256": page.canonical_sha256,
                "width": w, "height": h, "p_relpath": "masks/p.png", "e_relpath": "masks/e.png",
                "u_relpath": "masks/u.png", "a_relpath": "masks/a.png", "r_relpath": "masks/r.png",
                "mask_sha256": mask_hash, "coverage": {"total_pixels": pixels, "protected_pixels": w + h - 1,
                "editable_pixels": (w - 1) * (h - 1), "uncertain_pixels": 0,
                "protected_ratio": f64::from(w + h - 1) / pixels as f64,
                "editable_ratio": f64::from((w - 1) * (h - 1)) / pixels as f64, "uncertain_ratio": 0}
            }),
        )?;
        save(
            root.path().join(format!("masks/{id}.regions.json")),
            &json!({
                "schema_version": 1, "page_id": id, "mask_rev": 1, "mask_sha256": mask_hash,
                "regions": [{"label": 1, "bounds": [1, 1, w - 1, h - 1], "required": true, "resolved": true,
                    "srgb": [245, 245, 245]}], "findings": [], "bubble_bounds": [], "text_bounds": []
            }),
        )?;
        for (source, dest) in [
            ("palette.json", "color-bible.json"),
            ("style.json", "style-lock.json"),
        ] {
            fs::copy(staging.join(source), root.path().join(dest))?;
        }
        save(
            root.path().join("scene-context.json"),
            &json!({"revision": 0, "overrides": []}),
        )?;
        let mut layer: ColorLayer = serde_json::from_value(json!({
            "page_id": id, "revision": rev, "mode": if host { ColorMode::SmoothField } else { ColorMode::RegionFlat },
            "algorithm_version": colorcore_rs::COMPOSE_ALGORITHM_VERSION, "source_sha256": page.canonical_sha256, "mask_rev": 1,
            "palette_rev": 1, "style_rev": 1, "scene_rev": 0, "field_relpath": "layers/field.rgb-f32le",
            "alpha_relpath": "layers/field.alpha", "layer_sha256": Sha256Digest::from_bytes(b"field")
        }))?;
        fs::write(root.resolve(&layer.field_relpath)?, vec![0; pixels * 12])?;
        fs::write(root.resolve(&layer.alpha_relpath)?, zero)?;
        layer.layer_sha256 = layer_digest(&root, &layer)?;
        save(root.path().join(format!("layers/{id}.json")), &layer)?;
        let render = format!("rendered/{id}.png");
        fs::copy(
            root.resolve(&page.canonical_relpath)?,
            root.path().join(&render),
        )?;
        let project = commit_project(&root, &project)?;
        let evidence =
            build_render_evidence(&project, &root, &id, "author", vec![], candidate.as_ref())?;
        write_render_evidence(&root, &evidence)?;
        let qa = check_page(&project, &root, &id, &QaPolicy::builtin()?)?;
        let pack = build_review_pack(&project, &root, &id, &qa)?;
        let mut ledger = ReviewLedger {
            schema_version: 1,
            run_id: "fixture-review".into(),
            entries: vec![],
        };
        let mut pass = ReviewPass {
            run_id: "fixture-review",
            item_id: "",
            mode: ReviewMode::SequentialRolePass,
            worker_id: None,
        };
        for item in &pack.items {
            pass.item_id = &item.item_id;
            ledger
                .entries
                .push(review_entry(&project, &root, &id, &pass)?);
        }
        record_review(&root, &ledger)?;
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
                "artifacts": [{ "path": render, "sha256": evidence.rendered_sha256, "width": w, "height": h }]
            }),
        )?;
        Ok((root, job, before_review))
    }

    fn assert_live(base: &Path, expected: &str) -> Result<()> {
        let result = live(&base.join("live.json"));
        assert_eq!(live_case(String::new(), Some(&result)).0, expected);
        assert_eq!(result?.local_export, "pass");
        Ok(())
    }

    fn assert_publication_rejected(base: &Path) {
        let result = live(&base.join("live.json"));
        let error = result
            .as_ref()
            .err()
            .expect("invalid host provenance must block publication");
        assert!(error.to_string().contains("blocked publication"), "{error}");
        assert_eq!(live_case(String::new(), Some(&result)).0, "fail");
    }

    #[test]
    fn local_export_without_host_jobs_does_not_pass_a22() -> Result<()> {
        let temp = tempfile::tempdir()?;
        live_fixture(temp.path(), false)?;
        assert_live(temp.path(), "pending_live_host")
    }

    #[test]
    fn a22_keeps_passing_after_another_tool_starts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (root, job, before_review) = live_fixture(temp.path(), true)?;
        assert_live(temp.path(), "pass")?;
        let mut tool_b: HostCapabilities = read_json(&root.path().join("host-capabilities.json"))?;
        tool_b.tool_identity = "tool B".into();
        tool_b.native_mask = CapabilitySupport::Supported;
        let staging = temp.path().join("fixture");
        let later = colorizer_host::prepare_jobs(
            &before_review,
            &root,
            &tool_b,
            &read_json(&staging.join("palette.json"))?,
            &read_json(&staging.join("style.json"))?,
            job.mode,
        )?;
        let later = later.first().ok_or("missing alternate host job")?;
        assert_ne!(later.render_job_id, job.render_job_id);
        colorizer_host::begin_attempt(&root, &later.render_job_id, &tool_b)?;
        assert_live(temp.path(), "pass")
    }

    #[test]
    fn a22_requires_current_successful_original_ingestion() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (root, job, _) = live_fixture(temp.path(), true)?;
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
