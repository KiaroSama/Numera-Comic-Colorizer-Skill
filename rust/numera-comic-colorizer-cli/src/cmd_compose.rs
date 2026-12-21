use crate::{
    cli::{Device, Mode},
    cmd_masks, cmd_workflow,
    files::*,
};
use colorcore_rs::{
    CanonicalImage, ComposeOptions, DeclaredTransform, RegionColorPlan, SmoothFieldConfig,
    build_region_flat_field, compose_page_with_budget, extract_smooth_field,
    validate_and_register_candidate,
};
use colorizer_ir::*;
use colorizer_review::{
    RegionEvidence, build_render_evidence_with_mask_budget, layer_digest, scene_region_color,
    write_render_evidence,
};
use image::DynamicImage;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufWriter, Write},
    path::Path,
};

#[path = "compose_buffers.rs"]
mod compose_buffers;
use compose_buffers::{
    PageBuffers, active_mask_limit, page_buffer_limit, reserve_dependencies, reserve_project_rows,
};

#[path = "compose_estimate.rs"]
pub(crate) mod compose_estimate;

#[path = "compose_png.rs"]
mod compose_png;
use compose_png::write_rendered;

fn core<T>(v: colorcore_rs::CoreResult<T>) -> ColorizerResult<T> {
    v.map_err(|e| invalid(e.to_string()))
}
fn colors(
    p: &Page,
    regions: &RegionEvidence,
    bible: &ColorBible,
    approved_cast: Option<&cast::ApprovedCast>,
    lighting: Option<&SceneLightingOverride>,
    deps: &mut Vec<PaletteDependency>,
) -> ColorizerResult<RegionColorPlan> {
    let mut plan = RegionColorPlan::default();
    for r in &regions.regions {
        if !r.resolved {
            if r.required {
                return Err(invalid(format!(
                    "required region {} has no approved swatch",
                    r.label
                )));
            }
            continue;
        }
        let srgb = r
            .srgb
            .ok_or_else(|| invalid("resolved region has no RGB swatch"))?;
        if let (Some(c), Some(s), Some(k)) = (&r.character_id, &r.state_id, &r.swatch_key) {
            if let Some(cast) = approved_cast {
                cast.sheet_for(c, s)?;
            }
            let swatch = bible
                .characters
                .iter()
                .find(|x| &x.character_id == c && &x.state_id == s)
                .and_then(|x| x.swatches.get(k))
                .filter(|x| x.status == ReviewStatus::Approved)
                .ok_or_else(|| invalid("region references an unapproved swatch"))?;
            if srgb != swatch.srgb {
                return Err(invalid("region swatch is stale"));
            }
            deps.push(PaletteDependency {
                page_id: p.page_id.clone(),
                region_id: RegionId::new(r.label.to_string())?,
                character_id: c.clone(),
                state_id: s.clone(),
            });
        } else if r.character_id.is_some() || r.state_id.is_some() || r.swatch_key.is_some() {
            return Err(invalid("incomplete region swatch binding"));
        }
        if plan
            .regions
            .insert(r.label, scene_region_color(srgb, lighting))
            .is_some()
        {
            return Err(invalid("duplicate region color"));
        }
    }
    Ok(plan)
}
#[derive(Default)]
struct ReviewedColors<'a> {
    rows: BTreeMap<u16, &'a colorizer_review::RequiredRegion>,
    targets: BTreeMap<u16, RegionTarget>,
}

impl<'a> ReviewedColors<'a> {
    fn from_masks(
        regions: &'a RegionEvidence,
        buffers: &colorizer_vision::MaskBuffers,
        masks: &MaskSet,
        labels_sha256: &Sha256Digest,
    ) -> ColorizerResult<Self> {
        let targets = colorizer_vision::region_targets(buffers, &masks.r_relpath, labels_sha256)?;
        let rows: BTreeMap<_, _> = regions.regions.iter().map(|row| (row.label, row)).collect();
        if rows.len() != regions.regions.len()
            || rows.len() != targets.len()
            || targets.iter().any(|(label, target)| {
                rows.get(label)
                    .is_none_or(|row| row.bounds != target.bounds)
            })
        {
            return Err(invalid(
                "reviewed regions differ from the current label raster",
            ));
        }
        Ok(Self { rows, targets })
    }

    // Older requests can omit colors or targets. Every location or color that
    // was supplied must still describe this exact region of the page.
    fn matches(&self, job: &RenderJobRequest) -> bool {
        job.region_mappings.iter().all(|mapping| {
            let id = mapping.region_id.as_str();
            let Ok(label) = id.parse::<u16>() else {
                return mapping.target.is_none() && !id.bytes().all(|b| b.is_ascii_digit());
            };
            (mapping.target.is_none() || id == label.to_string())
                && self.rows.get(&label).is_some_and(|row| {
                    row.resolved
                        && row.srgb == Some(mapping.srgb)
                        && row.character_id == mapping.character_id
                        && row.state_id == mapping.state_id
                        && row.swatch_key.as_deref().unwrap_or("manual-rgb") == mapping.swatch_key
                        && mapping
                            .target
                            .as_ref()
                            .is_none_or(|t| self.targets.get(&label) == Some(t))
                })
        })
    }
}

#[derive(Clone, Copy)]
struct PageJobs<'a> {
    requests: &'a [RenderJobRequest],
    chosen: Option<&'a str>,
    buffers: Option<PageBuffers>,
}

fn selected_jobs<'a>(
    requests: &[RenderJobRequest],
    choices: &'a [String],
) -> ColorizerResult<BTreeMap<PageId, &'a str>> {
    let mut selected = BTreeMap::new();
    for id in choices {
        let request = requests
            .iter()
            .find(|job| &job.render_job_id == id)
            .ok_or_else(|| invalid("unknown render job for this project"))?;
        if selected
            .insert(request.page_id.clone(), id.as_str())
            .is_some()
        {
            return Err(invalid("choose at most one render job per page"));
        }
    }
    Ok(selected)
}

fn host_input(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
    colors: &ReviewedColors<'_>,
    jobs: PageJobs<'_>,
    revisions: [u64; 3],
    cast_approval: Option<&Sha256Digest>,
) -> ColorizerResult<(CanonicalImage, ValidatedCandidate)> {
    let selected = jobs.requests.iter().filter(|job| {
        job.covers_page(page)
            && job.source_sha256 == page.canonical_sha256
            && job.mask_rev == masks.revision
            && [job.palette_rev, job.style_rev, job.scene_rev] == revisions
            && job.cast_approval_sha256.as_ref() == cast_approval
            && job.mode == ColorMode::SmoothField
            && job.expected_role != ArtifactRole::PaletteSheet
            && colors.matches(job)
    });
    // Prefer a verified result covering every resolved label. An older request can
    // omit targets, so retain it only when no complete result is ready.
    let required = colors.rows.values().filter(|row| row.resolved).count();
    let (complete, legacy): (Vec<_>, Vec<_>) = selected.partition(|job| {
        job.region_mappings
            .iter()
            .filter(|m| m.target.is_some())
            .count()
            == required
    });
    let mut matched: Option<(&RenderJobRequest, (ValidatedCandidate, DynamicImage))> = None;
    let mut failure = None;
    for group in [complete, legacy] {
        let chosen_in_group = jobs
            .chosen
            .is_some_and(|id| group.iter().any(|request| request.render_job_id == id));
        let mut available = false;
        for request in group {
            if chosen_in_group && jobs.chosen != Some(request.render_job_id.as_str()) {
                continue;
            }
            let retained = matched
                .as_ref()
                .map_or(0, |(_, (_, image))| image.as_bytes().len() as u64);
            let limit = jobs
                .buffers
                .map(|plan| plan.host_limit(retained))
                .transpose()?;
            let result = match colorizer_host::load_eligible_image_with_budget(
                root,
                &request.render_job_id,
                limit,
            ) {
                Ok(Some(result)) => result,
                Ok(None) => continue,
                Err(error @ ColorizerError::BudgetExhausted(_)) => return Err(error),
                Err(error) => {
                    let id = request.render_job_id.as_str();
                    let error = cmd_workflow::job_record_error(id, error);
                    if jobs.chosen == Some(id) {
                        return Err(error);
                    }
                    failure.get_or_insert(error);
                    continue;
                }
            };
            available = true;
            if jobs.chosen.is_some_and(|id| id != request.render_job_id) {
                break;
            }
            if let Some((previous, _)) = matched.replace((request, result)) {
                return Err(invalid(format!(
                    "multiple current verified candidates for this page ({}). Choose --job {} or --job {}",
                    page.page_id, previous.render_job_id, request.render_job_id
                )));
            }
            if jobs.chosen.is_some() {
                break;
            }
        }
        // An explicit choice resolves ties only within the highest verified group.
        if available || chosen_in_group {
            break;
        }
    }
    let (request, (candidate, img)) = matched.ok_or_else(|| {
        if jobs.chosen.is_some() {
            invalid(format!(
                "selected job is ineligible for page {}",
                page.page_id
            ))
        } else {
            failure.unwrap_or_else(|| {
                ColorizerError::MissingArtifact("verified full-page smooth-field candidate".into())
            })
        }
    })?;
    let t = candidate
        .declared_transform
        .as_ref()
        .unwrap_or(&request.transform);
    if let Some(plan) = jobs.buffers {
        plan.admit_registration(img.width(), img.height())?;
    }
    let img = canonical(img, page.bit_depth)?;
    let transform = match t.kind {
        TransformKind::Identity => DeclaredTransform::Identity,
        TransformKind::UniformScalePad => DeclaredTransform::UniformScalePad {
            src_w: t.src_width,
            src_h: t.src_height,
            dst_w: t.dst_width,
            dst_h: t.dst_height,
            pad_left: t.pad_left,
            pad_top: t.pad_top,
            scale_x: f64::from(t.scale_x),
            scale_y: f64::from(t.scale_y),
        },
    };
    Ok((
        core(validate_and_register_candidate(
            (page.width, page.height),
            &img,
            transform,
        ))?,
        candidate,
    ))
}

pub(crate) fn run(
    project_path: &Path,
    device: Device,
    budget_mib: u64,
    mode: Mode,
    choices: &[String],
    chroma_only: bool,
    adopt: Option<&Path>,
) -> ColorizerResult<Value> {
    if chroma_only && !matches!(mode, Mode::SmoothField) {
        return Err(invalid("--chroma-only requires --mode smooth-field"));
    }
    if !choices.is_empty() && !matches!(mode, Mode::SmoothField) {
        return Err(invalid("--job requires --mode smooth-field"));
    }
    let root = open(project_path)?;
    let lock = root.lock()?;
    if !matches!(budget_mib.checked_mul(1024 * 1024), Some(1..)) {
        return Err(invalid("invalid compute memory budget"));
    }
    let smooth = matches!(mode, Mode::SmoothField);
    let available = page_buffer_limit(&root, budget_mib, smooth)?;
    let mut p = load_project_unlocked(&root)?;
    let available = reserve_project_rows(available, p.pages.len())?;
    let mut accepted = crate::cmd_batch::accepted_outputs(&root, &p, adopt)?;
    let approved_cast = colorizer_ir::cast::approved_cast(&root, &p)?;
    let revision = |n: Option<u64>| {
        n.ok_or_else(|| {
            ColorizerError::MissingArtifact("locked palette, style and scene revisions".into())
        })
    };
    let revisions = [
        revision(p.color_bible_rev)?,
        revision(p.style_lock_rev)?,
        revision(p.scene_context_rev)?,
    ];
    let bible: ColorBible = read(&path(&root, "color-bible.json")?)?;
    if !bible.locked || bible.revision != revisions[0] {
        return Err(invalid("locked palette is stale"));
    }
    if let Some(cast) = &approved_cast {
        cast.validate_palette(&bible)?;
    }
    let scene: SceneContext = read(&path(&root, "scene-context.json")?)?;
    if scene.revision != revisions[2] {
        return Err(invalid("scene context is stale"));
    }
    let preference = device.into();
    let (mut backend, info) = core(colorizer_gpu::select_backend(
        preference,
        colorizer_gpu::MemoryBudget { bytes: 0 },
    ))?;
    let requests = if matches!(mode, Mode::SmoothField) {
        // load_eligible_image verifies the attempt history for each candidate.
        // A damaged history must not hide a valid result from a different job.
        cmd_workflow::requests(&root)?
    } else {
        Vec::new()
    };
    let mut selected = selected_jobs(&requests, choices)?;
    let mut deps: Vec<PaletteDependency> =
        optional(&path(&root, crate::cmd_palette::DEPENDENCIES)?)?.unwrap_or_default();
    let next = p
        .revision
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("render revisions".into()))?;
    let mut paths = p
        .pages
        .iter()
        .filter(|page| {
            page.classification != PageClassification::Colored
                && !(page.rendered_rev.is_some() && page.rendered_rev == page.review_rev)
        })
        .flat_map(|page| {
            let id = &page.page_id;
            [
                format!("layers/{id}.json"),
                format!("layers/{id}-{next}.rgb-f32le"),
                format!("layers/{id}-{next}.alpha"),
                format!("rendered/{id}.png"),
                format!("rendered/{id}.evidence.json"),
            ]
        })
        .map(RelativeWorkPath::new)
        .collect::<ColorizerResult<Vec<_>>>()?;
    paths.push(RelativeWorkPath::new(crate::cmd_palette::DEPENDENCIES)?);
    with_artifact_transaction(&root, &lock, &paths, || {
        let mut proofs = BTreeMap::new();
        let mut rows = Vec::new();
        for page in &mut p.pages {
            if page.classification == PageClassification::Colored
                || (page.rendered_rev.is_some() && page.rendered_rev == page.review_rev)
            {
                continue;
            }
            let page_available = reserve_dependencies(available, &deps)?;
            let page_buffers = PageBuffers::new(
                active_mask_limit(&root, page, page_available)?,
                page,
                smooth,
            )?;
            let mask_buffer_budget = page_buffers.mask_buffer_budget()?;
            let (masks, buffers, regions, labels_sha256) =
                cmd_masks::load_snapshot_with_buffer_budget(&root, page, mask_buffer_budget)?;
            let mut labels = [0u64; 1024];
            for &label in &buffers.r {
                labels[usize::from(label) / 64] |= 1 << (label % 64);
            }
            let label_count = labels
                .iter()
                .map(|word| word.count_ones() as usize)
                .sum::<usize>();
            let page_buffers = page_buffers.reserve_regions(
                label_count.max(regions.regions.len()),
                masks.r_relpath.as_str().len(),
            )?;
            let reviewed_colors =
                ReviewedColors::from_masks(&regions, &buffers, &masks, &labels_sha256)?;
            page_buffers.admit_field(smooth)?;
            let gpu = matches!(backend, colorizer_gpu::ComputeBackend::Gpu(_));
            let mut budget_fallback = None;
            let (strip_budget, gpu_budget) = match page_buffers.compute(gpu) {
                Err(err) if gpu && preference == colorizer_gpu::DevicePreference::Auto => {
                    budget_fallback = Some(err.to_string());
                    page_buffers.compute(false)?
                }
                result => result?,
            };
            let mut has_material_targets = false;
            for scope in bible
                .characters
                .iter()
                .flat_map(|c| &c.anchors)
                .filter_map(|a| a.scope.as_ref())
                .filter(|s| s.page_id == page.page_id)
            {
                scope.validate(page, &masks)?;
                has_material_targets = true;
            }
            let src = canonical(
                colorizer_vision::still::verified_png_with_buffer_budget(
                    &root.resolve(&page.canonical_relpath)?,
                    (page.width, page.height),
                    &page.canonical_sha256,
                    page_buffers.source_buffer_budget()?,
                )?,
                page.bit_depth,
            )?;
            deps.retain(|d| d.page_id != page.page_id);
            let plan = colors(
                page,
                &regions,
                &bible,
                approved_cast.as_ref(),
                scene.lighting_for(&page.page_id)?,
                &mut deps,
            )?;
            let (mut field, candidate) = match mode {
                Mode::RegionFlat => (core(build_region_flat_field(&buffers, &plan))?, None),
                Mode::SmoothField => {
                    let (aligned, candidate) = host_input(
                        &root,
                        page,
                        &masks,
                        &reviewed_colors,
                        PageJobs {
                            requests: &requests,
                            chosen: selected.remove(&page.page_id),
                            buffers: Some(page_buffers),
                        },
                        revisions,
                        approved_cast.as_ref().map(|cast| cast.packet_sha256()),
                    )?;
                    if has_material_targets {
                        let geometry = core(colorcore_rs::check_proposal_spatial_correspondence(
                            &src,
                            &aligned,
                            &buffers,
                            &plan,
                            &Default::default(),
                        ))?;
                        if geometry.protected_changed_pixels != 0
                            || geometry.ink_detail_losses != 0
                            || geometry.novel_chromatic_edges != 0
                            || geometry.structure_edge_mismatches != 0
                            || geometry.screentone_drift_exceeded
                        {
                            return Err(invalid(
                                "material candidate changes protected samples, contours, or source tone",
                            ));
                        }
                    }
                    (
                        core(extract_smooth_field(
                            &src,
                            &aligned,
                            &buffers,
                            &plan,
                            &SmoothFieldConfig::default(),
                        ))?,
                        Some(candidate),
                    )
                }
            };
            if chroma_only {
                core(crate::chroma::retain_tone(&src, &mut field, &plan))?;
            }
            let kernel: &dyn colorcore_rs::ComputeKernel = if budget_fallback.is_some() {
                &colorcore_rs::CpuComputeKernel
            } else {
                if let colorizer_gpu::ComputeBackend::Gpu(kernel) = &mut backend {
                    core(kernel.set_memory_budget(gpu_budget))?;
                }
                &backend
            };
            let compute = compose_page_with_budget(
                &src,
                &buffers,
                &field,
                &ComposeOptions::default(),
                kernel,
                strip_budget,
            );
            if let colorizer_gpu::ComputeBackend::Gpu(kernel) = &mut backend {
                core(kernel.set_memory_budget(colorizer_gpu::MemoryBudget { bytes: 0 }))?;
            }
            let (output, fallback) = match compute {
                Ok(output) => {
                    let fallback = output
                        .fallback_reason
                        .clone()
                        .or(budget_fallback)
                        .or_else(|| info.fallback_reason.clone());
                    (output, fallback)
                }
                Err(e)
                    if preference == colorizer_gpu::DevicePreference::Auto
                        && matches!(backend, colorizer_gpu::ComputeBackend::Gpu(_)) =>
                {
                    (
                        core(compose_page_with_budget(
                            &src,
                            &buffers,
                            &field,
                            &ComposeOptions::default(),
                            &colorcore_rs::CpuComputeKernel,
                            strip_budget,
                        ))?,
                        Some(e.to_string()),
                    )
                }
                Err(e) => return Err(invalid(e.to_string())),
            };
            drop(src);
            drop(buffers);
            let next = p
                .revision
                .checked_add(1)
                .ok_or_else(|| ColorizerError::BudgetExhausted("render revisions".into()))?;
            let id = &page.page_id;
            let field_relpath = RelativeWorkPath::new(format!("layers/{id}-{next}.rgb-f32le"))?;
            let alpha_relpath = RelativeWorkPath::new(format!("layers/{id}-{next}.alpha"))?;
            let field_path = root.resolve(&field_relpath)?;
            colorizer_ir::journal::atomic_write_with(&field_path, |file| {
                let mut writer = BufWriter::new(file);
                for v in field.field_linear_rgb.iter().flatten() {
                    writer.write_all(&v.to_le_bytes())?;
                }
                Ok(writer.flush()?)
            })?;
            bytes(&root.resolve(&alpha_relpath)?, &field.alpha)?;
            let field_len = std::mem::size_of_val(field.field_linear_rgb.as_slice()) as u64;
            let mut layer = ColorLayer {
                page_id: id.clone(),
                revision: next,
                mode: mode.into(),
                algorithm_version: field.algorithm_version,
                source_sha256: page.canonical_sha256.clone(),
                mask_rev: masks.revision,
                palette_rev: revisions[0],
                style_rev: revisions[1],
                scene_rev: revisions[2],
                field_relpath,
                alpha_relpath,
                layer_sha256: Sha256Digest::from_bounded_file(&field_path, field_len)?,
            };
            layer.layer_sha256 = layer_digest(&root, &layer)?;
            crate::files::json(&root, format!("layers/{id}.json"), &layer)?;
            drop(field.field_linear_rgb);
            drop(field.alpha);
            drop(field.region_ids);
            write_rendered(
                &output.image,
                page.has_alpha,
                &path(&root, format!("rendered/{id}.png"))?,
            )?;
            page.layer_rev = Some(next);
            page.rendered_rev = Some(next);
            page.review_rev = None;
            proofs.insert(id.clone(), (candidate, mask_buffer_budget));
            rows.push(json!({"page_id":id,"revision":next,"backend":output.backend_used,"fallback_reason":fallback,"protected_changed_pixels":output.protected_changed_pixels,"chroma_only":chroma_only}));
        }
        if !selected.is_empty() {
            return Err(invalid(
                "selected jobs must belong to pages awaiting composition",
            ));
        }
        if accepted.keys().any(|id| !proofs.contains_key(id)) {
            return Err(invalid("adopted page was not composed in this revision"));
        }
        if !rows.is_empty() {
            for (page_id, (candidate, mask_buffer_budget)) in &proofs {
                let page = p
                    .pages
                    .iter()
                    .find(|page| &page.page_id == page_id)
                    .ok_or_else(|| invalid("proof page is missing"))?;
                let limit =
                    active_mask_limit(&root, page, reserve_dependencies(available, &deps)?)?;
                let mask_buffer_budget = (*mask_buffer_budget)
                    .min(PageBuffers::new(limit, page, smooth)?.mask_buffer_budget()?);
                let mut evidence = build_render_evidence_with_mask_budget(
                    &p,
                    &root,
                    page_id,
                    "coordinator",
                    vec![],
                    candidate.as_ref(),
                    Some(mask_buffer_budget),
                )?;
                if let Some((worker, digest)) = accepted.remove(page_id) {
                    if digest != evidence.rendered_sha256 {
                        return Err(ColorizerError::DigestMismatch(format!(
                            "adopted render {page_id}"
                        )));
                    }
                    evidence.prior_workers.push(worker);
                }
                write_render_evidence(&root, &evidence)?;
            }
            crate::files::json(&root, crate::cmd_palette::DEPENDENCIES, &deps)?;
            p.status = ProjectStatus::ReviewRequired;
            commit_project_with_lock(&root, &p, &lock)?;
        }
        Ok(Value::Array(rows))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_field_rejects_closed_attempt_even_if_candidate_pointer_remains() {
        let temp = tempfile::tempdir().unwrap();
        colorizer_host::generate_exchange_examples(temp.path()).unwrap();
        let root = WorkRoot::open(temp.path()).unwrap();
        let project = load_project(&root).unwrap();
        let page = &project.pages[0];
        let request: RenderJobRequest = read(&temp.path().join("request.json")).unwrap();
        let result: RenderJobResult = read(&temp.path().join("result.json")).unwrap();
        let mut page_before_masks = page.clone();
        page_before_masks.mask_rev = None;
        let (masks, _, _) = colorizer_vision::build_masks(
            &page_before_masks,
            &source(&root, page).unwrap(),
            &colorizer_vision::ProtectionPolicy::default(),
            &root,
        )
        .unwrap();
        assert_eq!(masks.revision, request.mask_rev);
        let revisions = [request.palette_rev, request.style_rev, request.scene_rev];
        let jobs = PageJobs {
            requests: std::slice::from_ref(&request),
            chosen: None,
            buffers: None,
        };
        let colors = ReviewedColors::default();
        colorizer_host::ingest_result(&root, &result).unwrap();
        assert!(host_input(&root, page, &masks, &colors, jobs, revisions, None).is_ok());
        let changed_approval = Sha256Digest::from_bytes(b"new cast approval");
        assert!(
            host_input(
                &root,
                page,
                &masks,
                &colors,
                jobs,
                revisions,
                Some(&changed_approval)
            )
            .is_err()
        );
        let history_file = path(
            &root,
            format!("jobs/{}.attempts.json", request.render_job_id),
        )
        .unwrap();
        let history: Vec<RenderAttempt> = read(&history_file).unwrap();
        for state in [JobState::Failed, JobState::Cancelled, JobState::Quarantined] {
            let mut history = history.clone();
            let attempt = history.last_mut().unwrap();
            attempt.state = state;
            attempt.events.last_mut().unwrap().state = state;
            bytes(&history_file, &serde_json::to_vec(&history).unwrap()).unwrap();
            assert!(
                host_input(&root, page, &masks, &colors, jobs, revisions, None).is_err(),
                "{state:?}"
            );
        }
    }
}
