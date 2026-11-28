use crate::{cli::Masks, files::*};
use colorizer_ir::*;
use colorizer_review::{RegionEvidence, RequiredRegion, write_region_evidence};
use colorizer_vision::{MaskBuffers, ProtectionKind, ProtectionPolicy};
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
    if colorizer_review::mask_digest(page, masks.revision, &b)? != masks.mask_sha256 {
        return Err(ColorizerError::DigestMismatch("mask rasters".into()));
    }
    let regions: RegionEvidence =
        read(&path(root, format!("masks/{}.regions.json", page.page_id))?)?;
    if regions.schema_version != SCHEMA_VERSION
        || regions.page_id != page.page_id
        || regions.mask_rev != masks.revision
    {
        return Err(invalid("stale region evidence"));
    }
    Ok((masks, b, regions))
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
    let (root, mut p) = project(project_path)?;
    let ids: Vec<_> = pages(&p, selected)?
        .into_iter()
        .map(|p| p.page_id.clone())
        .collect();
    let mut result = Vec::new();
    for page in p.pages.iter_mut().filter(|p| ids.contains(&p.page_id)) {
        if matches!(action, Masks::Inspect { .. }) {
            let (m, _, r) = load(&root, page)?;
            result.push(json!({"masks":m,"regions":r}));
            continue;
        }
        let img = source(&root, page)?;
        let policy = ProtectionPolicy::default();
        let (m, b, r, old) = if let Masks::Revise { r#override, .. } = &action {
            let (m, _, r) = load(&root, page)?;
            let o: Override = read(r#override)?;
            let n = o.p.len();
            let (m, b, regions) = colorizer_vision::apply_mask_revision(
                page,
                &m,
                MaskBuffers {
                    width: o.width,
                    height: o.height,
                    p: o.p,
                    e: o.e,
                    u: o.u,
                    a: o.a,
                    r: vec![0; n],
                },
                &root,
            )?;
            (m, b, regions, Some((r, o.regions)))
        } else {
            let (m, b, r) = colorizer_vision::build_masks(page, &img, &policy, &root)?;
            page.mask_rev = Some(m.revision);
            page.invalidate_color();
            (m, b, r, None)
        };
        let (bubble_bounds, text_bounds, bindings) = match old {
            Some((old, b)) => (old.bubble_bounds, old.text_bounds, b),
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
                        .flat_map(|s| protected_bounds(&detection.protected, page.width, s.bounds))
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
        for r in r.regions {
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
            regions,
            findings: r.findings,
            bubble_bounds,
            text_bounds,
        };
        crate::files::json(&root, format!("masks/{}.json", page.page_id), &m)?;
        write_region_evidence(&root, &evidence)?;
        colorizer_vision::render_mask_overlay_png(
            &img,
            &b,
            path(&root, format!("masks/{}.overlay.png", page.page_id))?,
        )?;
        result.push(json!({"masks":m,"regions":evidence}));
    }
    if !matches!(action, Masks::Inspect { .. }) {
        p.status = ProjectStatus::InProgress;
        commit_project(&root, &p)?;
    }
    Ok(Value::Array(result))
}

#[cfg(test)]
mod tests {
    #[test]
    fn bubble_evidence_excludes_unprotected_corners() {
        let mask = [0, 255, 0, 255, 255, 255, 0, 255, 0];
        assert_eq!(
            super::protected_bounds(&mask, 3, [0, 0, 3, 3]),
            [[1, 0, 1, 1], [0, 1, 3, 1], [1, 2, 1, 1]]
        );
    }
}
