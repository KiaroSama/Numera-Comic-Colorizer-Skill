use crate::{cli::Masks, files::*};
use colorizer_ir::*;
use colorizer_review::{RegionEvidence, RequiredRegion, write_region_evidence};
use colorizer_vision::{
    MaskBuffers, MaskRevisionOptions, ProtectionKind, ProtectionPolicy, RegionMap,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

fn checked_bindings(rows: Vec<RequiredRegion>) -> ColorizerResult<BTreeMap<u16, RequiredRegion>> {
    let mut bindings = BTreeMap::new();
    for row in rows {
        let label = row.label;
        if bindings.insert(label, row).is_some() {
            return Err(invalid(format!("duplicate region evidence label {label}")));
        }
    }
    Ok(bindings)
}

pub(crate) fn load(
    root: &WorkRoot,
    page: &Page,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence)> {
    let (masks, buffers, regions, _) = load_snapshot(root, page)?;
    Ok((masks, buffers, regions))
}

pub(crate) fn load_snapshot(
    root: &WorkRoot,
    page: &Page,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence, Sha256Digest)> {
    load_snapshot_with_buffer_limits(root, page, Page::MAX_PNG_BYTES, 256 << 20)
}

pub(crate) fn load_snapshot_with_buffer_budget(
    root: &WorkRoot,
    page: &Page,
    buffer_bytes: u64,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence, Sha256Digest)> {
    load_snapshot_using(root, page, |masks| {
        colorizer_vision::masks::load_verified_masks_with_buffer_budget(
            root,
            page,
            masks,
            buffer_bytes,
        )
    })
}

pub(crate) fn load_snapshot_with_buffer_limits(
    root: &WorkRoot,
    page: &Page,
    mask_file_limit: u64,
    mask_decode_limit: u64,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence, Sha256Digest)> {
    load_snapshot_using(root, page, |masks| {
        colorizer_vision::masks::load_verified_masks_with_buffer_limits(
            root,
            page,
            masks,
            mask_file_limit,
            mask_decode_limit,
        )
    })
}

fn load_snapshot_using(
    root: &WorkRoot,
    page: &Page,
    load: impl FnOnce(&MaskSet) -> ColorizerResult<(MaskBuffers, Sha256Digest)>,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionEvidence, Sha256Digest)> {
    let masks: MaskSet = read(&path(root, format!("masks/{}.json", page.page_id))?)?;
    let (b, labels_sha256) = load(&masks)?;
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
    Ok((masks, b, regions, labels_sha256))
}

#[derive(Deserialize)]
struct SavedRegions {
    schema_version: u32,
    mask_rev: u64,
    mask_sha256: Sha256Digest,
    #[serde(flatten)]
    map: RegionMap,
}

fn verify_region_map(
    root: &WorkRoot,
    page: &Page,
    digest: &Sha256Digest,
    buffers: &MaskBuffers,
    evidence: &RegionEvidence,
) -> ColorizerResult<()> {
    let saved: SavedRegions = read(&path(root, format!("regions/{}.json", page.page_id))?)?;
    if saved.schema_version != SCHEMA_VERSION
        || saved.map.page_id != page.page_id
        || (saved.map.width, saved.map.height) != (page.width, page.height)
        || Some(saved.mask_rev) != page.mask_rev
        || &saved.mask_sha256 != digest
        || saved.map.regions != colorizer_vision::region_census(buffers)?
    {
        return Err(invalid("region map does not match the current mask"));
    }
    crate::cmd_mask_tools::checked_regions(evidence, &saved.map.regions)?;
    Ok(())
}

pub(crate) fn verify_workspace_masks(root: &WorkRoot, page: &Page) -> ColorizerResult<()> {
    let (masks, buffers, evidence) = load(root, page)?;
    verify_region_map(root, page, &masks.mask_sha256, &buffers, &evidence)
}

pub(crate) fn verify_render_inputs(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
) -> ColorizerResult<colorizer_review::RenderEvidence> {
    let (author, buffers, evidence) =
        colorizer_review::verify_render_evidence(project, root, page)?;
    verify_region_map(root, page, &author.mask_sha256, &buffers, &evidence)?;
    Ok(author)
}

pub(crate) fn write_region_map(
    root: &WorkRoot,
    masks: &MaskSet,
    map: &RegionMap,
) -> ColorizerResult<()> {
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
#[serde(deny_unknown_fields)]
struct Override {
    width: u32,
    height: u32,
    #[serde(default)]
    p: Option<Vec<u8>>,
    #[serde(default)]
    e: Option<Vec<u8>>,
    #[serde(default)]
    u: Option<Vec<u8>>,
    #[serde(default)]
    a: Option<Vec<u8>>,
    #[serde(default)]
    r: Option<Vec<u16>>,
    #[serde(default)]
    p_png: Option<PathBuf>,
    #[serde(default)]
    e_png: Option<PathBuf>,
    #[serde(default)]
    u_png: Option<PathBuf>,
    #[serde(default)]
    a_png: Option<PathBuf>,
    #[serde(default)]
    r_png: Option<PathBuf>,
    reason: Option<String>,
    reviewed_artwork: Option<ArtworkOverride>,
    reviewed_uncertainty: Option<crate::reviewed_uncertainty::UncertaintyReview>,
    #[serde(default)]
    allow_false_positive_removal: bool,
    #[serde(default)]
    regions: Vec<RequiredRegion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtworkOverride {
    #[serde(flatten)]
    review: ArtworkReview,
    mask_png: PathBuf,
}

fn dual_plane(name: &str) -> ColorizerError {
    invalid(format!(
        "mask override plane {name} cannot specify both inline array and PNG path"
    ))
}

fn load_plane(
    name: &str,
    inline: Option<Vec<u8>>,
    png_path: Option<&Path>,
    base_dir: &Path,
    width: u32,
    height: u32,
) -> ColorizerResult<Option<Vec<u8>>> {
    let raw = match (inline, png_path) {
        (Some(_), Some(_)) => return Err(dual_plane(name)),
        (inline, None) => return Ok(inline),
        (None, Some(raw)) => raw,
    };
    let bytes = read_plane_file(name, raw, base_dir)?;
    Ok(Some(colorizer_vision::decode_gray_plane(
        name, &bytes, width, height,
    )?))
}

fn read_plane_file(name: &str, raw: &Path, base_dir: &Path) -> ColorizerResult<Vec<u8>> {
    read_override_image(name, raw, base_dir, 32 << 20)
}

pub(crate) fn read_override_image(
    name: &str,
    raw: &Path,
    base_dir: &Path,
    max_bytes: u64,
) -> ColorizerResult<Vec<u8>> {
    let resolved = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        if raw.has_root()
            || matches!(
                raw.components().next(),
                Some(std::path::Component::Prefix(_))
            )
        {
            return Err(invalid(format!(
                "mask override plane {name} PNG path must be absolute or relative to the manifest"
            )));
        }
        base_dir.join(raw)
    };
    let check_link = |meta: &fs::Metadata| {
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = false;
        if meta.file_type().is_symlink() || reparse {
            return Err(invalid(format!(
                "mask override plane {name} PNG path must not contain symlinks or reparse points"
            )));
        }
        Ok(())
    };
    let parents: Vec<_> = resolved
        .ancestors()
        .skip(1)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    for parent in parents.into_iter().rev() {
        check_link(&fs::symlink_metadata(parent)?)?;
    }
    let metadata = fs::symlink_metadata(&resolved)?;
    check_link(&metadata)?;
    if !metadata.is_file() {
        return Err(invalid(format!(
            "mask override plane {name} PNG must be a regular file"
        )));
    }
    let too_large =
        || ColorizerError::BudgetExhausted(format!("mask override plane {name} PNG bytes"));
    if metadata.len() > max_bytes {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    fs::File::open(resolved)?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }

    Ok(bytes)
}

pub(crate) fn run(action: Masks) -> ColorizerResult<Value> {
    let (project_path, selected) = match &action {
        Masks::Build { project, page } | Masks::Inspect { project, page } => {
            (project, page.as_deref())
        }
        Masks::Revise { project, page, .. }
        | Masks::GuideColors { project, page, .. }
        | Masks::Refine { project, page, .. }
        | Masks::ImportDetections { project, page, .. }
        | Masks::Hints { project, page, .. } => (project, Some(page.as_str())),
    };
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
    if let Masks::GuideColors { page, manifest, .. } = &action {
        return crate::cmd_guide_colors::run(&root, &lock, &mut p, page, manifest);
    }
    let selected_pages = pages(&p, selected)?;
    if let Masks::Hints { spacing, .. } = &action {
        return crate::cmd_mask_tools::hints(&root, &p, selected_pages[0], *spacing);
    }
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
    let mut prepared = None;
    if matches!(
        action,
        Masks::Refine { .. } | Masks::ImportDetections { .. }
    ) {
        let page = selected_pages[0];
        let (current, mut buffers, mut evidence) = load(&root, page)?;
        let img = source(&root, page)?;
        let changed = crate::cmd_mask_tools::transform(&action, &img, &current, &mut buffers)?;
        if changed.is_empty() {
            return Ok(json!([{"masks":current,"regions":evidence,"changed":false}]));
        }
        // Even if the raster bounds stay the same, losing pixels invalidates the binding.
        let bindings = std::mem::take(&mut evidence.regions)
            .into_iter()
            .filter(|r| !changed.contains(&r.label))
            .collect();
        prepared = Some((img, (current, buffers, evidence, bindings)));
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
            let (img, transformed) = match prepared.take() {
                Some((img, revision)) => (img, Some(revision)),
                None => (source(&root, page)?, None),
            };
            let policy = ProtectionPolicy::default();
            let mut automatic_shapes = Vec::new();
            let (m, b, r, old) = if let Some((current, buffers, evidence, bindings)) = transformed {
                let bindings = checked_bindings(bindings)?;
                let (m, b, r) = if matches!(action, Masks::Refine { .. }) {
                    colorizer_vision::apply_label_revision(page, &current, buffers, &root)?
                } else {
                    colorizer_vision::apply_mask_revision(page, &current, buffers, &root)?
                };
                (m, b, r, Some((evidence, bindings, false)))
            } else if let Masks::Revise {
                r#override, reason, ..
            } = &action
            {
                let (m, before, r) = load(&root, page)?;
                let o: Override = read(r#override)?;
                let bindings = checked_bindings(o.regions)?;
                let base_dir = r#override.parent().unwrap_or_else(|| Path::new("."));
                let plane = |name, inline, png: Option<&Path>| {
                    load_plane(name, inline, png, base_dir, page.width, page.height)?
                        .ok_or_else(|| invalid(format!("mask override missing plane {name}")))
                };
                let p = plane("p", o.p, o.p_png.as_deref())?;
                let e = plane("e", o.e, o.e_png.as_deref())?;
                let u = plane("u", o.u, o.u_png.as_deref())?;
                let a = plane("a", o.a, o.a_png.as_deref())?;
                let removed = before
                    .p
                    .iter()
                    .zip(&p)
                    .any(|(&before, &after)| before != 0 && after == 0);
                let labels = match (o.r, o.r_png.as_deref()) {
                    (Some(_), Some(_)) => return Err(dual_plane("r")),
                    (Some(labels), None) => labels,
                    (None, Some(png)) => plane("r", None, Some(png))?
                        .into_iter()
                        .map(u16::from)
                        .collect(),
                    (None, None) if e.len() == before.r.len() => before
                        .r
                        .iter()
                        .zip(&e)
                        .map(|(&id, &editable)| if editable != 0 { id } else { 0 })
                        .collect(),
                    (None, None) => vec![0; p.len()],
                };
                let original_reason = reason.as_deref().or(o.reason.as_deref());
                if removed
                    && o.reviewed_uncertainty.is_some()
                    && original_reason.is_none_or(|s| s.trim().is_empty())
                {
                    return Err(invalid(
                        "removing proposed protection requires its own correction reason",
                    ));
                }
                let inspection = o
                    .reviewed_uncertainty
                    .as_ref()
                    .map(|review| {
                        review.validate(base_dir, &m, &img, &before.u, &e, original_reason)
                    })
                    .transpose()?;
                let artwork = o
                    .reviewed_artwork
                    .as_ref()
                    .map(|item| {
                        read_plane_file("reviewed artwork", &item.mask_png, base_dir)
                            .map(|bytes| (&item.review, bytes))
                    })
                    .transpose()?;
                let (m, b, regions) = colorizer_vision::apply_mask_revision_with_options(
                    page,
                    &m,
                    MaskBuffers {
                        width: o.width,
                        height: o.height,
                        p,
                        e,
                        u,
                        a,
                        r: labels,
                    },
                    &root,
                    MaskRevisionOptions {
                        allow_false_positive_removal: o.allow_false_positive_removal,
                        reason: inspection.as_deref().or(original_reason),
                        reviewed_artwork: artwork.as_ref().map(|(review, png)| {
                            colorizer_vision::ReviewedArtworkInput { review, png }
                        }),
                    },
                )?;
                (m, b, regions, Some((r, bindings, removed)))
            } else {
                let prior_u = page
                    .mask_rev
                    .map(|_| load(&root, page).map(|(_, buffers, _)| buffers.u))
                    .transpose()?;
                let (m, b, r, shapes) = colorizer_vision::masks::build_masks_with_shapes(
                    page,
                    &img,
                    &policy,
                    &root,
                    prior_u.as_deref(),
                )?;
                automatic_shapes = shapes;
                page.mask_rev = Some(m.revision);
                page.invalidate_color();
                (m, b, r, None)
            };
            let (bubble_bounds, text_bounds, mut bindings) = match old {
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
                None => (
                    automatic_shapes
                        .iter()
                        .filter(|s| {
                            matches!(
                                s.kind,
                                ProtectionKind::Balloon | ProtectionKind::OpenBalloon
                            )
                        })
                        .flat_map(|s| protected_bounds(&b.p, page.width, s.bounds))
                        .collect(),
                    automatic_shapes
                        .iter()
                        .filter(|s| s.kind == ProtectionKind::TextOrMark)
                        .map(|s| s.bounds)
                        .collect(),
                    BTreeMap::new(),
                ),
            };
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
            let mut row = json!({"masks":m,"regions":evidence});
            if matches!(
                action,
                Masks::Refine { .. } | Masks::ImportDetections { .. }
            ) {
                row["changed"] = true.into();
            }
            result.push(row);
        }
        p.status = ProjectStatus::InProgress;
        commit_project_with_lock(&root, &p, &lock)?;
        Ok(Value::Array(result))
    })
}

#[cfg(test)]
mod mask_detection_tests;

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
