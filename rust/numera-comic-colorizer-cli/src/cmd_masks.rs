use crate::{cli::Masks, files::*};
use colorizer_ir::*;
use colorizer_review::{RegionEvidence, RequiredRegion, write_region_evidence};
use colorizer_vision::{
    MaskBuffers, MaskRevisionOptions, ProtectionKind, ProtectionPolicy, RegionMap,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) fn load(
    root: &WorkRoot,
    page: &Page,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence)> {
    let masks: MaskSet = read(&path(root, format!("masks/{}.json", page.page_id))?)?;
    if masks.schema_version != SCHEMA_VERSION
        || masks.page_id != page.page_id
        || Some(masks.revision) != page.mask_rev
        || masks.source_sha256 != page.canonical_sha256
        || (masks.width, masks.height) != (page.width, page.height)
    {
        return Err(invalid("stale mask identity"));
    }
    let raster = |relative: &RelativeWorkPath| -> ColorizerResult<image::DynamicImage> {
        let f = std::fs::File::open(root.resolve(relative)?)?;
        let mut r =
            image::ImageReader::with_format(std::io::BufReader::new(f), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(page.width);
        limits.max_image_height = Some(page.height);
        r.limits(limits);
        let v = r.decode().map_err(|e| invalid(e.to_string()))?;
        if (v.width(), v.height()) != (page.width, page.height) {
            return Err(invalid("mask raster geometry mismatch"));
        }
        Ok(v)
    };
    let b = MaskBuffers {
        width: page.width,
        height: page.height,
        p: raster(&masks.p_relpath)?.into_luma8().into_raw(),
        e: raster(&masks.e_relpath)?.into_luma8().into_raw(),
        u: raster(&masks.u_relpath)?.into_luma8().into_raw(),
        a: raster(&masks.a_relpath)?.into_luma8().into_raw(),
        r: raster(&masks.r_relpath)?.into_luma16().into_raw(),
    };
    b.validate().map_err(|e| invalid(e.to_string()))?;
    let auto_p = colorizer_vision::load_auto_protection(page, &masks, root)?;
    if colorizer_ir::mask_digest(
        page,
        masks.revision,
        [&b.p, &b.e, &b.u, &b.a],
        &b.r,
        auto_p.as_deref(),
    )? != masks.mask_sha256
    {
        return Err(ColorizerError::DigestMismatch("mask rasters".into()));
    }
    let regions: RegionEvidence =
        read(&path(root, format!("masks/{}.regions.json", page.page_id))?)?;
    if regions.schema_version != SCHEMA_VERSION
        || regions.page_id != page.page_id
        || regions.mask_rev != masks.revision
        || regions
            .mask_sha256
            .as_ref()
            .is_some_and(|hash| hash != &masks.mask_sha256)
    {
        return Err(invalid("stale region evidence"));
    }
    Ok((masks, b, regions))
}

fn write_region_map(root: &WorkRoot, masks: &MaskSet, map: &RegionMap) -> ColorizerResult<()> {
    std::fs::create_dir_all(path(root, "regions")?)?;
    crate::files::json(
        root,
        format!("regions/{}.json", map.page_id),
        &json!({
            "schema_version": SCHEMA_VERSION,
            "page_id": map.page_id,
            "width": map.width,
            "height": map.height,
            "mask_rev": masks.revision,
            "mask_sha256": masks.mask_sha256,
            "regions": map.regions,
            "findings": map.findings,
        }),
    )
}

fn protected_bounds(mask: &[u8], width: u32, [x, y, w, h]: [u32; 4]) -> Vec<[u32; 4]> {
    let mut bounds = Vec::new();
    for row in y..y + h {
        let mut pos = x;
        while pos < x + w {
            let protected = |col| mask[(row * width + col) as usize] != 0;
            if !protected(pos) {
                pos += 1;
                continue;
            }
            let start = pos;
            while pos < x + w && protected(pos) {
                pos += 1;
            }
            bounds.push([start, row, pos - start, 1]);
        }
    }
    bounds
}

#[derive(Deserialize)]
struct Override {
    width: u32,
    height: u32,
    p: Vec<u8>,
    e: Vec<u8>,
    u: Vec<u8>,
    a: Vec<u8>,
    r: Option<Vec<u16>>,
    reason: Option<String>,
    #[serde(default)]
    allow_false_positive_removal: bool,
    #[serde(default)]
    regions: Vec<RequiredRegion>,
}

pub(crate) fn run(action: Masks) -> ColorizerResult<Value> {
    let (project_path, selected) = match &action {
        Masks::Build { project, page } | Masks::Inspect { project, page } => {
            (project, page.as_deref())
        }
        Masks::Revise { project, page, .. } => (project, Some(page.as_str())),
    };
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
    let selected_pages = pages(&p, selected)?;
    if matches!(action, Masks::Build { .. }) {
        for &page in &selected_pages {
            if page.mask_rev.is_none() {
                continue;
            }
            let (current, _, _) = load(&root, page)?;
            if colorizer_vision::has_confirmed_or_manual_protection(page, &current, &root)? {
                return Err(ColorizerError::Conflict(format!(
                    "page {} has confirmed or manual protection, or its protection provenance is unverified; use `masks revise` instead of `masks build`",
                    page.page_id
                )));
            }
        }
    }
    let ids: Vec<_> = selected_pages
        .into_iter()
        .map(|p| p.page_id.clone())
        .collect();
    if matches!(action, Masks::Inspect { .. }) {
        let mut result = Vec::new();
        for page in p.pages.iter().filter(|page| ids.contains(&page.page_id)) {
            let (masks, _, regions) = load(&root, page)?;
            result.push(json!({"masks": masks, "regions": regions}));
        }
        return Ok(Value::Array(result));
    }
    let paths = ids
        .iter()
        .flat_map(|id| {
            [
                format!("masks/{id}.json"),
                format!("masks/{id}.regions.json"),
                format!("masks/{id}.overlay.png"),
                format!("regions/{id}.json"),
            ]
        })
        .map(RelativeWorkPath::new)
        .collect::<ColorizerResult<Vec<_>>>()?;
    let revisions = p
        .pages
        .iter()
        .filter(|page| ids.contains(&page.page_id))
        .map(|page| {
            let revision = page
                .mask_rev
                .unwrap_or_default()
                .checked_add(1)
                .ok_or_else(|| ColorizerError::BudgetExhausted("mask revisions".into()))?;
            Ok((page.page_id.clone(), revision))
        })
        .collect::<ColorizerResult<Vec<_>>>()?;
    with_mask_artifact_transaction(&root, &lock, &paths, &revisions, || {
        let mut result = Vec::new();
        for page in p.pages.iter_mut().filter(|p| ids.contains(&p.page_id)) {
            let img = source(&root, page)?;
            let policy = ProtectionPolicy::default();
            let (m, b, r, old) = if let Masks::Revise {
                r#override, reason, ..
            } = &action
            {
                let (m, before, r) = load(&root, page)?;
                let o: Override = read(r#override)?;
                let n = o.p.len();
                let removed = before
                    .p
                    .iter()
                    .zip(&o.p)
                    .any(|(&before, &after)| before != 0 && after == 0);
                let fallback_r = if o.e.len() == before.r.len() {
                    before
                        .r
                        .iter()
                        .zip(&o.e)
                        .map(|(&id, &editable)| if editable != 0 { id } else { 0 })
                        .collect()
                } else {
                    vec![0; n]
                };
                let (m, b, regions) = colorizer_vision::apply_mask_revision_with_options(
                    page,
                    &m,
                    MaskBuffers {
                        width: o.width,
                        height: o.height,
                        p: o.p,
                        e: o.e,
                        u: o.u,
                        a: o.a,
                        r: o.r.unwrap_or(fallback_r),
                    },
                    &root,
                    MaskRevisionOptions {
                        allow_false_positive_removal: o.allow_false_positive_removal,
                        reason: reason.as_deref().or(o.reason.as_deref()),
                    },
                )?;
                (m, b, regions, Some((r, o.regions, removed)))
            } else {
                let (m, b, r) = colorizer_vision::build_masks(page, &img, &policy, &root)?;
                page.mask_rev = Some(m.revision);
                page.invalidate_color();
                (m, b, r, None)
            };
            let (bubble_bounds, text_bounds, bindings) = match old {
                Some((old, bindings, removed)) => {
                    let retain = |bounds: Vec<[u32; 4]>| -> ColorizerResult<Vec<[u32; 4]>> {
                        if !removed {
                            return Ok(bounds);
                        }
                        let mut remaining = Vec::new();
                        for rect in bounds {
                            let [x, y, w, h] = rect;
                            if x.checked_add(w).is_none_or(|right| right > page.width)
                                || y.checked_add(h).is_none_or(|bottom| bottom > page.height)
                            {
                                return Err(invalid("detector bounds lie outside the page"));
                            }
                            remaining.extend(protected_bounds(&b.p, page.width, rect));
                        }
                        Ok(remaining)
                    };
                    (
                        retain(old.bubble_bounds)?,
                        retain(old.text_bounds)?,
                        bindings,
                    )
                }
                None => {
                    let detection = colorizer_vision::detect_protection(&img, policy.halo)?;
                    (
                        detection
                            .shapes
                            .iter()
                            .filter(|s| {
                                matches!(
                                    s.kind,
                                    ProtectionKind::Balloon | ProtectionKind::OpenBalloon
                                )
                            })
                            .flat_map(|s| {
                                protected_bounds(&detection.protected, page.width, s.bounds)
                            })
                            .collect(),
                        detection
                            .shapes
                            .iter()
                            .filter(|s| s.kind == ProtectionKind::TextOrMark)
                            .map(|s| s.bounds)
                            .collect(),
                        Vec::new(),
                    )
                }
            };
            let mut bindings = bindings
                .into_iter()
                .map(|r| (r.label, r))
                .collect::<std::collections::BTreeMap<_, _>>();
            let mut regions = Vec::new();
            for r in &r.regions {
                let row = bindings.remove(&r.id).unwrap_or(RequiredRegion {
                    label: r.id,
                    bounds: r.bounds,
                    required: true,
                    resolved: false,
                    character_id: None,
                    state_id: None,
                    swatch_key: None,
                    srgb: None,
                });
                if row.bounds != r.bounds {
                    return Err(invalid("region evidence bounds do not match the mask"));
                }
                regions.push(row);
            }
            if !bindings.is_empty() {
                return Err(invalid("unknown region evidence label"));
            }
            let evidence = RegionEvidence {
                schema_version: SCHEMA_VERSION,
                page_id: page.page_id.clone(),
                mask_rev: m.revision,
                mask_sha256: Some(m.mask_sha256.clone()),
                regions,
                findings: r.findings.clone(),
                bubble_bounds,
                text_bounds,
            };
            crate::files::json(&root, format!("masks/{}.json", page.page_id), &m)?;
            write_region_evidence(&root, &evidence)?;
            write_region_map(&root, &m, &r)?;
            colorizer_vision::render_mask_overlay_png(
                &img,
                &b,
                path(&root, format!("masks/{}.overlay.png", page.page_id))?,
            )?;
            result.push(json!({"masks":m,"regions":evidence}));
        }
        p.status = ProjectStatus::InProgress;
        commit_project_with_lock(&root, &p, &lock)?;
        Ok(Value::Array(result))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revise_writes_semantic_region_map_bound_to_the_new_mask() {
        let temp = tempfile::tempdir().unwrap();
        colorizer_host::generate_exchange_examples(temp.path()).unwrap();
        let root = WorkRoot::open(temp.path()).unwrap();
        let mut project = load_project(&root).unwrap();
        let page_id = project.pages[0].page_id.to_string();
        project.pages[0].mask_rev = None;
        commit_project(&root, &project).unwrap();
        run(Masks::Build {
            project: temp.path().into(),
            page: Some(page_id.clone()),
        })
        .unwrap();

        let override_file = temp.path().join("override.json");
        let labels: Vec<_> = (0..16).map(|i| if i % 4 < 2 { 17 } else { 23 }).collect();
        std::fs::write(&override_file, serde_json::to_vec(&json!({
            "width": 4, "height": 4, "p": vec![0; 16], "e": vec![255; 16], "u": vec![0; 16], "a": vec![255; 16], "r": labels,
        })).unwrap()).unwrap();
        run(Masks::Revise {
            project: temp.path().into(),
            page: page_id.clone(),
            r#override: override_file,
            reason: None,
        })
        .unwrap();
        let project = load_project(&root).unwrap();
        let (masks, buffers, evidence) = load(&root, &project.pages[0]).unwrap();
        let region_map: Value =
            read(&path(&root, format!("regions/{page_id}.json")).unwrap()).unwrap();
        assert_eq!(region_map["mask_sha256"], json!(masks.mask_sha256));
        assert_eq!(evidence.mask_sha256, Some(masks.mask_sha256));
        assert_eq!(buffers.r, labels);
        assert_eq!(
            region_map["regions"],
            json!([
                {"id": 17, "bounds": [0, 0, 2, 4], "pixel_count": 8},
                {"id": 23, "bounds": [2, 0, 2, 4], "pixel_count": 8},
            ])
        );
    }

    #[test]
    fn bubble_evidence_excludes_unprotected_corners() {
        let mask = [0, 255, 0, 255, 255, 255, 0, 255, 0];
        assert_eq!(
            super::protected_bounds(&mask, 3, [0, 0, 3, 3]),
            [[1, 0, 1, 1], [0, 1, 3, 1], [1, 2, 1, 1]]
        );
    }
}
