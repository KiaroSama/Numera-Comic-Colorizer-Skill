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
    let mut ids = BTreeMap::new();
    for (target, label) in buffers.r.iter_mut().zip(labels.pixels()) {
        let raw = label.0[0];
        *target = if raw == 0 {
            0
        } else {
            let next = u16::try_from(ids.len() + 1);
            match ids.entry(raw) {
                std::collections::btree_map::Entry::Occupied(e) => *e.get(),
                std::collections::btree_map::Entry::Vacant(e) => *e.insert(next.map_err(|_| {
                    ColorizerError::BudgetExhausted("editable component count".into())
                })?),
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
    let mut regions = BTreeMap::<u16, ArtRegion>::new();
    let width = buffers.width as usize;
    for (i, &id) in buffers.r.iter().enumerate() {
        if (id == 0) != (buffers.e[i] == 0) {
            return Err(ColorizerError::Validation(
                "region ID lies outside the editable class".into(),
            ));
        }
        if id == 0 {
            continue;
        }
        let bounds = [(i % width) as u32, (i / width) as u32, 1, 1];
        let row = regions.entry(id).or_insert(ArtRegion {
            id,
            bounds,
            pixel_count: 0,
        });
        row.bounds = union(row.bounds, bounds);
        row.pixel_count += 1;
    }
    Ok(regions.into_values().collect())
}

/// Compute the exact bounds and first member of each nonzero native label.
pub fn region_targets(
    buffers: &MaskBuffers,
    labels_path: &RelativeWorkPath,
    labels_sha256: &Sha256Digest,
) -> ColorizerResult<BTreeMap<u16, RegionTarget>> {
    crate::flatting::validate_labels(buffers)?;
    let width = buffers.width as usize;
    let mut targets = BTreeMap::<u16, RegionTarget>::new();
    for (index, &label) in buffers
        .r
        .iter()
        .enumerate()
        .filter(|(_, label)| **label != 0)
    {
        let x = (index % width) as u32;
        let y = (index / width) as u32;
        let pixel = [x, y, 1, 1];
        let target = targets.entry(label).or_insert_with(|| RegionTarget {
            label,
            bounds: pixel,
            interior: [x, y],
            labels_relpath: labels_path.clone(),
            labels_sha256: labels_sha256.clone(),
        });
        target.bounds = union(target.bounds, pixel);
    }
    Ok(targets)
}

/// Returns the validated census in ascending label order.
pub fn region_census(buffers: &MaskBuffers) -> ColorizerResult<Vec<ArtRegion>> {
    crate::flatting::validate_labels(buffers)?;
    census(buffers)
}
