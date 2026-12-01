use crate::{cli::Masks, cmd_masks, files::*};
use colorizer_ir::*;
use colorizer_review::RegionEvidence;
use colorizer_vision::{
    DetectionManifest, MaskBuffers, RegionInteriorPoints, interior_points, refine_labels,
    spaced_interior_points,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Only these two commands revise a single existing page by construction.
pub(crate) fn transform(
    action: &Masks,
    image: &image::DynamicImage,
    current: &MaskSet,
    buffers: &mut MaskBuffers,
) -> ColorizerResult<BTreeSet<u16>> {
    match action {
        Masks::Refine {
            radius,
            ink_threshold,
            ..
        } => {
            let labels = refine_labels(image, buffers, *radius, *ink_threshold)?;
            let changed = buffers
                .r
                .iter()
                .zip(&labels)
                .filter_map(|(&was, &now)| (was != now).then_some(was))
                .collect();
            buffers.r = labels;
            Ok(changed)
        }
        Masks::ImportDetections { manifest, .. } => {
            let input: DetectionManifest = read(manifest)?;
            input.apply(current, buffers)
        }
        _ => Err(invalid("expected a mask refinement or detection import")),
    }
}

pub(crate) fn hints(
    root: &WorkRoot,
    project: &Project,
    page: &Page,
    spacing: Option<u32>,
) -> ColorizerResult<Value> {
    let spacing = spacing
        .map(|value| {
            std::num::NonZeroU32::new(value).ok_or_else(|| invalid("spacing must be positive"))
        })
        .transpose()?;
    let source = canonical(source(root, page)?, page.bit_depth)?;
    let (current, masks, evidence) = cmd_masks::load(root, page)?;
    let bible: ColorBible = read(&path(root, "color-bible.json")?)?;
    if bible.schema_version != SCHEMA_VERSION
        || !bible.locked
        || Some(bible.revision) != project.color_bible_rev
        || bible.content_sha256
            != Sha256Digest::from_bytes(&serde_json::to_vec(&(bible.revision, &bible.characters))?)
    {
        return Err(invalid(
            "hints require the current, digest-verified locked palette",
        ));
    }
    let mut swatches = BTreeMap::new();
    for state in &bible.characters {
        for (key, swatch) in &state.swatches {
            if swatches
                .insert((&state.character_id, &state.state_id, key), swatch)
                .is_some()
            {
                return Err(invalid("duplicate character palette swatch"));
            }
        }
    }
    let mut points = match spacing {
        Some(spacing) => spaced_interior_points(&source, &masks, spacing)?,
        None => interior_points(&source, &masks)?
            .into_iter()
            .map(|(label, primary)| {
                let points = RegionInteriorPoints {
                    primary,
                    additional: Vec::new(),
                };
                (label, points)
            })
            .collect(),
    };
    let geometry = colorizer_vision::region_census(&masks)?;
    let mut rows = checked_regions(&evidence, &geometry)?;
    let available: u64 = points
        .values()
        .map(|region| region.primary.active_pixels)
        .sum();
    let mut covered = 0u64;
    let mut hinted_regions = 0usize;
    let mut hints = Vec::new();
    for region in geometry {
        let row = rows
            .remove(&region.id)
            .ok_or_else(|| invalid("missing region evidence"))?;
        if !row.resolved {
            continue;
        }
        let binding = match (&row.character_id, &row.state_id, &row.swatch_key) {
            (Some(c), Some(s), Some(k)) => (c, s, k),
            (None, None, None) => continue,
            _ => return Err(invalid("incomplete region swatch binding")),
        };
        let swatch = swatches
            .get(&binding)
            .filter(|s| {
                s.status == ReviewStatus::Approved
                    && Some(s.srgb) == row.srgb
                    && &s.key == binding.2
            })
            .ok_or_else(|| invalid("region swatch is missing, unapproved, or stale"))?;
        if let Some(points) = points.remove(&row.label) {
            covered += points.primary.active_pixels;
            hinted_regions += 1;
            for point in std::iter::once(points.primary).chain(points.additional) {
                hints.push(json!({
                    "region_id": row.label,
                    "xy": point.xy,
                    "clearance": point.clearance,
                    "region_pixels": region.pixel_count,
                    "active_pixels": point.active_pixels,
                    "character_id": binding.0,
                    "state_id": binding.1,
                    "swatch_key": binding.2,
                    "swatch_version": swatch.version,
                    "srgb": swatch.srgb,
                }));
            }
        }
    }
    Ok(json!({
        "schema_version": SCHEMA_VERSION,
        "page_id": page.page_id,
        "width": page.width,
        "height": page.height,
        "source_sha256": page.canonical_sha256,
        "mask_rev": current.revision,
        "mask_sha256": current.mask_sha256,
        "palette_rev": bible.revision,
        "palette_sha256": bible.content_sha256,
        "hints": hints,
        "coverage": {
            "total_regions": evidence.regions.len(),
            "hinted_regions": hinted_regions,
            "active_pixels": available,
            "hinted_region_active_pixels": covered,
            "unhinted_active_pixels": available - covered,
        }
    }))
}

pub(crate) fn checked_regions<'a>(
    evidence: &'a RegionEvidence,
    geometry: &[colorizer_vision::ArtRegion],
) -> ColorizerResult<BTreeMap<u16, &'a colorizer_review::RequiredRegion>> {
    let rows: BTreeMap<_, _> = evidence.regions.iter().map(|r| (r.label, r)).collect();
    if rows.len() != evidence.regions.len()
        || rows.len() != geometry.len()
        || geometry
            .iter()
            .any(|r| rows.get(&r.id).is_none_or(|entry| entry.bounds != r.bounds))
    {
        return Err(invalid(
            "region evidence does not match the current label raster",
        ));
    }
    Ok(rows)
}
