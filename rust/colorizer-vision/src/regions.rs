use crate::{Rect, classify::mask_image, crops::union};
use colorcore_rs::MaskBuffers;
use colorizer_ir::{
    ColorizerError, ColorizerResult, DefectFinding, PageId, RegionTarget, RelativeWorkPath,
    Sha256Digest,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtRegion {
    pub id: u16,
    pub bounds: Rect,
    pub pixel_count: u64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionMap {
    pub page_id: PageId,
    pub width: u32,
    pub height: u32,
    pub regions: Vec<ArtRegion>,
    pub findings: Vec<DefectFinding>,
}

pub(crate) fn assign_regions(
    page_id: PageId,
    buffers: &mut MaskBuffers,
) -> ColorizerResult<RegionMap> {
    let image = mask_image(buffers.width, buffers.height, buffers.e.clone())
        .ok_or_else(|| ColorizerError::Validation("editable mask dimensions".into()))?;
    let labels = imageproc::region_labelling::connected_components(
        &image,
        imageproc::region_labelling::Connectivity::Four,
        image::Luma([0]),
    );
    let mut map = Vec::<u16>::new();
    let mut next_id = 0usize;
    for (target, &raw) in buffers.r.iter_mut().zip(labels.as_raw()) {
        *target = if raw == 0 {
            0
        } else {
            let idx = raw as usize;
            if idx >= map.len() {
                map.resize(idx + 1, 0);
            }
            let mapped = map[idx];
            if mapped != 0 {
                mapped
            } else {
                next_id += 1;
                let id = u16::try_from(next_id).map_err(|_| {
                    ColorizerError::BudgetExhausted("editable component count".into())
                })?;
                map[idx] = id;
                id
            }
        };
    }
    region_map(page_id, buffers)
}

pub(crate) fn region_map(page_id: PageId, buffers: &MaskBuffers) -> ColorizerResult<RegionMap> {
    Ok(RegionMap {
        page_id,
        width: buffers.width,
        height: buffers.height,
        regions: census(buffers)?,
        findings: Vec::new(),
    })
}

pub(crate) fn census(buffers: &MaskBuffers) -> ColorizerResult<Vec<ArtRegion>> {
    let mut regions = Vec::<ArtRegion>::new();
    let width = buffers.width as usize;
    let height = buffers.height as usize;
    for y in 0..height {
        let base = y * width;
        let yu = y as u32;
        for x in 0..width {
            let i = base + x;
            let id = buffers.r[i];
            if (id == 0) != (buffers.e[i] == 0) {
                return Err(ColorizerError::Validation(
                    "region ID lies outside the editable class".into(),
                ));
            }
            if id == 0 {
                continue;
            }
            let idx = usize::from(id);
            if idx >= regions.len() {
                regions.resize(
                    idx + 1,
                    ArtRegion {
                        id: 0,
                        bounds: [0, 0, 0, 0],
                        pixel_count: 0,
                    },
                );
            }
            let bounds = [x as u32, yu, 1, 1];
            let row = &mut regions[idx];
            if row.pixel_count == 0 {
                row.id = id;
                row.bounds = bounds;
            } else {
                row.bounds = union(row.bounds, bounds);
            }
            row.pixel_count += 1;
        }
    }
    Ok(regions.into_iter().filter(|r| r.pixel_count > 0).collect())
}

/// Compute the exact bounds and first member of each nonzero native label.
pub fn region_targets(
    buffers: &MaskBuffers,
    labels_path: &RelativeWorkPath,
    labels_sha256: &Sha256Digest,
) -> ColorizerResult<BTreeMap<u16, RegionTarget>> {
    crate::flatting::validate_labels(buffers)?;
    let width = buffers.width as usize;
    let height = buffers.height as usize;
    let mut targets = BTreeMap::<u16, RegionTarget>::new();
    for y in 0..height {
        let base = y * width;
        let yu = y as u32;
        for x in 0..width {
            let label = buffers.r[base + x];
            if label == 0 {
                continue;
            }
            let xu = x as u32;
            let pixel = [xu, yu, 1, 1];
            let target = targets.entry(label).or_insert_with(|| RegionTarget {
                label,
                bounds: pixel,
                interior: [xu, yu],
                labels_relpath: labels_path.clone(),
                labels_sha256: labels_sha256.clone(),
            });
            target.bounds = union(target.bounds, pixel);
        }
    }
    Ok(targets)
}

/// Returns the validated census in ascending label order.
pub fn region_census(buffers: &MaskBuffers) -> ColorizerResult<Vec<ArtRegion>> {
    crate::flatting::validate_labels(buffers)?;
    census(buffers)
}
