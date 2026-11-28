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
    IngestOutcome, JobState, RelativeWorkPath, RenderJobResult, Sha256Digest, WorkRoot,
    load_project,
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
        require(
            fs::read(&marker)? == b"separately owned",
            "installer changed unrelated plugin",
        )?;
    }
    Ok(
        "Applied all five install formats in Unicode paths and verified unrelated plugin bytes."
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

fn live(path: &Path) -> Result<String> {
    let path = path.canonicalize()?;
    let base = path.parent().ok_or("live bundle has no parent")?;
    let bundle: LiveBundle = read_json(&path)?;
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
    Ok("Rendered artifact digests and dimensions, current preservation QA and review ledger, and reopened final package verified. Provider attribution is not independently authenticated.".into())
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
                    ("pass", mut details) => match &live {
                        Some(Ok(live_note)) => {
                            details.push(' ');
                            details.push_str(live_note);
                            ("pass", details)
                        }
                        _ => {
                            details.push_str(" Offline thumbnail quarantine passed; actual host behavior is pending.");
                            ("pending_live_host", details)
                        }
                    },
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
        Ok(note) => json!({"status":"pass","evidence":note}),
        Err(error) => json!({"status":"fail","evidence":error.to_string()}),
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
    #[test]
    fn verifies_cpu_samples() {
        assert!(super::raster_case(super::Device::Cpu).is_ok());
    }
    #[test]
    fn verifies_roundtrip_and_unfinished_export_gate() {
        assert!(super::io_case().is_ok());
    }
}
