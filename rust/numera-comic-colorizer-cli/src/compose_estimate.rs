use super::compose_buffers::{
    PageBuffers, active_mask_limit, page_buffer_limit, reserve_dependencies, reserve_project_rows,
};
use crate::{
    cli::Mode,
    files::{invalid, open, optional, path, read},
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, MaskSet, Page, PageClassification, Project, WorkRoot,
};
use colorizer_review::RegionEvidence;
use serde_json::{Value, json};
use std::path::Path;

pub(crate) fn run(project_path: &Path, budget_mib: u64, mode: Mode) -> ColorizerResult<Value> {
    if !matches!(budget_mib.checked_mul(1 << 20), Some(1..)) {
        return Err(invalid("invalid compute memory budget"));
    }
    let root = open(project_path)?;
    colorizer_io::with_read_snapshot(&root, || estimate(&root, budget_mib, mode))
}

fn estimate(root: &WorkRoot, budget_mib: u64, mode: Mode) -> ColorizerResult<Value> {
    // Refuse pending writes instead of running recovery.
    for intent in ["project.intent.json", "artifacts.intent.json"] {
        if path(root, intent)?.try_exists()? {
            return Err(ColorizerError::Conflict(
                "recover pending project writes before estimating".into(),
            ));
        }
    }
    let smooth = matches!(mode, Mode::SmoothField);
    let available = page_buffer_limit(root, budget_mib, smooth)?;
    let project: Project = read(&path(root, "project.json")?)?;
    project.validate()?;
    let shared = reserve_project_rows(available, project.pages.len())?;
    let dependencies: Vec<colorizer_ir::PaletteDependency> =
        optional(&path(root, crate::cmd_palette::DEPENDENCIES)?)?.unwrap_or_default();
    let shared = reserve_dependencies(shared, &dependencies)?;
    let pages = project.pages.iter().filter(|page| {
        page.classification != PageClassification::Colored
            && !(page.rendered_rev.is_some() && page.rendered_rev == page.review_rev)
    }).map(|page| match estimate_page(root, page, shared, smooth) {
        Ok(value) => value,
        Err(error) => json!({"page_id": page.page_id, "cpu": null, "gpu": null, "limiting_stage": error.to_string()}),
    }).collect::<Vec<_>>();
    Ok(json!({
        "project_revision": project.revision,
        "budget_mib": budget_mib,
        "shared_metadata_bytes": budget_mib * (1 << 20) - shared,
        "device_available": null,
        "palette_dependencies": "committed snapshot only, new entries during compose may increase memory use",
        "registration": if smooth { "unknown until a verified candidate is decoded" } else { "not required" },
        "estimate_only": true,
        "pages": pages
    }))
}

fn estimate_page(
    root: &WorkRoot,
    page: &Page,
    shared: u64,
    smooth: bool,
) -> ColorizerResult<Value> {
    let available = active_mask_limit(root, page, shared)?;
    let buffers = PageBuffers::new(available, page, smooth)?;
    let masks: MaskSet = read(&path(root, format!("masks/{}.json", page.page_id))?)?;
    let regions: RegionEvidence =
        read(&path(root, format!("masks/{}.regions.json", page.page_id))?)?;
    if page.mask_rev != Some(masks.revision)
        || masks.page_id != page.page_id
        || (masks.width, masks.height) != (page.width, page.height)
        || masks.source_sha256 != page.canonical_sha256
        || regions.page_id != page.page_id
        || regions.mask_rev != masks.revision
        || regions
            .mask_sha256
            .as_ref()
            .is_some_and(|hash| hash != &masks.mask_sha256)
    {
        return Err(invalid("stale mask or region metadata"));
    }
    let pixels = u64::from(page.width) * u64::from(page.height);
    let mut encoded = 0;
    for plane in [
        &masks.p_relpath,
        &masks.e_relpath,
        &masks.u_relpath,
        &masks.a_relpath,
        &masks.r_relpath,
    ]
    .into_iter()
    .chain(masks.auto_p_relpath.as_ref())
    {
        let file = root.resolve(plane)?.metadata()?;
        if !file.is_file() {
            return Err(invalid("mask plane must be a regular file"));
        }
        encoded = encoded.max(file.len());
    }
    if encoded > Page::MAX_PNG_BYTES
        || buffers
            .mask_buffer_budget()?
            .checked_sub(encoded)
            .is_none_or(|remaining| remaining < 2 * pixels)
    {
        return Err(ColorizerError::BudgetExhausted(
            "PNG file size and decoded mask buffers".into(),
        ));
    }
    let buffers =
        buffers.reserve_regions(regions.regions.len() + 1, masks.r_relpath.as_str().len())?;
    buffers.admit_field(smooth)?;
    let source = root.resolve(&page.canonical_relpath)?.metadata()?;
    if !source.is_file() {
        return Err(invalid("canonical source must be a regular file"));
    }
    if source.len() > Page::MAX_PNG_BYTES
        || buffers
            .source_buffer_budget()?
            .checked_sub(source.len())
            .is_none_or(|remaining| remaining < 8 * pixels)
    {
        return Err(ColorizerError::BudgetExhausted(
            "PNG file size and decoded source buffers".into(),
        ));
    }
    let compute = |gpu| match buffers.compute(gpu) {
        Ok((cpu, device)) => {
            json!({"fits": true, "strip_bytes": cpu.max_working_bytes, "tile_budget_bytes": if gpu { device.bytes } else { 0 }})
        }
        Err(error) => json!({"fits": false, "limiting_stage": error.to_string()}),
    };
    Ok(
        json!({"page_id":page.page_id, "active_metadata_bytes":shared-available,
        "cpu":compute(false), "gpu":compute(true), "raster_validity": "unverified"}),
    )
}
