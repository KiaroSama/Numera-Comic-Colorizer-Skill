use crate::{
    cli::{Device, Mode},
    cmd_masks, cmd_workflow,
    files::*,
};
use colorcore_rs::{
    BitDepth, CanonicalImage, ComposeBudget, ComposeOptions, DeclaredTransform, RegionColorPlan,
    SmoothFieldConfig, build_region_flat_field, compose_page_with_budget, extract_smooth_field,
    validate_and_register_candidate,
};
use colorizer_ir::*;
use colorizer_review::{
    RegionEvidence, build_render_evidence, layer_digest, scene_region_color, write_render_evidence,
};
use image::{DynamicImage, ImageBuffer, ImageFormat};
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Cursor, path::Path};

fn core<T>(v: colorcore_rs::CoreResult<T>) -> ColorizerResult<T> {
    v.map_err(|e| invalid(e.to_string()))
}
fn png(img: DynamicImage) -> ColorizerResult<Vec<u8>> {
    let mut writer = Cursor::new(Vec::new());
    img.write_to(&mut writer, ImageFormat::Png)
        .map_err(|e| invalid(e.to_string()))?;
    let bytes = writer.into_inner();
    if bytes.len() as u64 > Page::MAX_PNG_BYTES {
        return Err(ColorizerError::BudgetExhausted("rendered PNG size".into()));
    }
    Ok(bytes)
}
fn rendered(img: &CanonicalImage, has_alpha: bool) -> ColorizerResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    if !has_alpha {
        return match img.bit_depth() {
            BitDepth::Rgba8 => png(DynamicImage::ImageRgb8(
                ImageBuffer::from_raw(
                    w,
                    h,
                    img.bytes()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2]])
                        .collect(),
                )
                .ok_or_else(|| invalid("RGB8 dimensions"))?,
            )),
            BitDepth::Rgba16 => png(DynamicImage::ImageRgb16(
                ImageBuffer::from_raw(
                    w,
                    h,
                    img.bytes()
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            [
                                u16::from_le_bytes([p[0], p[1]]),
                                u16::from_le_bytes([p[2], p[3]]),
                                u16::from_le_bytes([p[4], p[5]]),
                            ]
                        })
                        .collect(),
                )
                .ok_or_else(|| invalid("RGB16 dimensions"))?,
            )),
        };
    }
    match img.bit_depth() {
        BitDepth::Rgba8 => png(DynamicImage::ImageRgba8(
            ImageBuffer::from_raw(w, h, img.bytes().to_vec())
                .ok_or_else(|| invalid("RGBA8 dimensions"))?,
        )),
        BitDepth::Rgba16 => png(DynamicImage::ImageRgba16(
            ImageBuffer::from_raw(
                w,
                h,
                img.bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes([p[0], p[1]]))
                    .collect(),
            )
            .ok_or_else(|| invalid("RGBA16 dimensions"))?,
        )),
    }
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
    let mut matched = None;
    let mut failure = None;
    for group in [complete, legacy] {
        let mut available = false;
        for request in group {
            let result = match colorizer_host::load_eligible_image(root, &request.render_job_id) {
                Ok(Some(result)) => result,
                Ok(None) => continue,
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
                continue;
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
        if available {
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
) -> ColorizerResult<Value> {
    if !choices.is_empty() && !matches!(mode, Mode::SmoothField) {
        return Err(invalid("--job requires --mode smooth-field"));
    }
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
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
    let budget = budget_mib
        .checked_mul(1024 * 1024)
        .filter(|&n| n > 0)
        .ok_or_else(|| invalid("invalid compute memory budget"))?;
    let preference = device.into();
    let cpu_cap = if preference == colorizer_gpu::DevicePreference::Cpu {
        budget
    } else {
        // Leave room for GPU buffers while CPU strip scratch is live.
        budget / 2
    };
    let strip_budget = ComposeBudget {
        max_working_bytes: cpu_cap.min(ComposeBudget::default().max_working_bytes as u64) as usize,
    };
    let (backend, info) = core(colorizer_gpu::select_backend(
        preference,
        colorizer_gpu::MemoryBudget {
            bytes: budget - strip_budget.max_working_bytes as u64,
        },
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
            let (masks, buffers, regions, labels_sha256) = cmd_masks::load_snapshot(&root, page)?;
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
            let src = canonical(source(&root, page)?, page.bit_depth)?;
            deps.retain(|d| d.page_id != page.page_id);
            let plan = colors(
                page,
                &regions,
                &bible,
                approved_cast.as_ref(),
                scene.lighting_for(&page.page_id)?,
                &mut deps,
            )?;
            let (field, candidate) = match mode {
                Mode::RegionFlat => (core(build_region_flat_field(&buffers, &plan))?, None),
                Mode::SmoothField => {
                    let (aligned, candidate) = host_input(
                        &root,
                        page,
                        &masks,
                        &ReviewedColors::from_masks(&regions, &buffers, &masks, &labels_sha256)?,
                        PageJobs {
                            requests: &requests,
                            chosen: selected.remove(&page.page_id),
                        },
                        revisions,
                        approved_cast.as_ref().map(|cast| cast.packet_sha256()),
                    )?;
                    if has_material_targets {
                        let geometry = core(colorcore_rs::check_spatial_correspondence(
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
            let compute = compose_page_with_budget(
                &src,
                &buffers,
                &field,
                &ComposeOptions::default(),
                &backend,
                strip_budget,
            );
            let (output, fallback) = match compute {
                Ok(output) => {
                    let fallback = output
                        .fallback_reason
                        .clone()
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
            let next = p
                .revision
                .checked_add(1)
                .ok_or_else(|| ColorizerError::BudgetExhausted("render revisions".into()))?;
            let id = &page.page_id;
            let field_relpath = RelativeWorkPath::new(format!("layers/{id}-{next}.rgb-f32le"))?;
            let alpha_relpath = RelativeWorkPath::new(format!("layers/{id}-{next}.alpha"))?;
            let field_bytes: Vec<_> = field
                .field_linear_rgb
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            bytes(&root.resolve(&field_relpath)?, &field_bytes)?;
            bytes(&root.resolve(&alpha_relpath)?, &field.alpha)?;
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
                layer_sha256: Sha256Digest::from_bytes(&field_bytes),
            };
            layer.layer_sha256 = layer_digest(&root, &layer)?;
            crate::files::json(&root, format!("layers/{id}.json"), &layer)?;
            bytes(
                &path(&root, format!("rendered/{id}.png"))?,
                &rendered(&output.image, page.has_alpha)?,
            )?;
            page.layer_rev = Some(next);
            page.rendered_rev = Some(next);
            page.review_rev = None;
            proofs.insert(id.clone(), candidate);
            rows.push(json!({"page_id":id,"revision":next,"backend":output.backend_used,"fallback_reason":fallback,"protected_changed_pixels":output.protected_changed_pixels}));
        }
        if !selected.is_empty() {
            return Err(invalid(
                "selected jobs must belong to pages awaiting composition",
            ));
        }
        if !rows.is_empty() {
            for (page_id, candidate) in &proofs {
                let evidence = build_render_evidence(
                    &p,
                    &root,
                    page_id,
                    "coordinator",
                    vec![],
                    candidate.as_ref(),
                )?;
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
