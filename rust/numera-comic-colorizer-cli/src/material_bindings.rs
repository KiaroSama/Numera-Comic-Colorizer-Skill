//! Apply reviewed page-specific anchors to the same region evidence used by compose and QA.
use crate::{cmd_masks, files::*};
use colorizer_ir::*;
use colorizer_review::RegionEvidence;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn approve(proposal: &mut ColorBible) {
    for state in &mut proposal.characters {
        for swatch in state.swatches.values_mut() {
            if !swatch.materials.is_empty() && swatch.status == ReviewStatus::Provisional {
                swatch.status = ReviewStatus::Approved;
            }
        }
        for anchor in &mut state.anchors {
            if anchor.scope.is_some() {
                anchor.verified = true;
            }
        }
    }
}

pub(crate) struct ScopedPage {
    masks: MaskSet,
    membership: BTreeMap<u16, Sha256Digest>,
    regions: RegionEvidence,
    geometry: BTreeMap<u16, ([u32; 4], [u32; 2])>,
    labels_sha256: Sha256Digest,
}
impl ScopedPage {
    pub(crate) fn load(root: &WorkRoot, page: &Page) -> ColorizerResult<Self> {
        let (masks, buffers, regions) = cmd_masks::load(root, page)?;
        Self::from_buffers(root, page, masks, &buffers, regions)
    }

    pub(crate) fn from_buffers(
        root: &WorkRoot,
        page: &Page,
        masks: MaskSet,
        buffers: &colorizer_vision::MaskBuffers,
        regions: RegionEvidence,
    ) -> ColorizerResult<Self> {
        let labels_sha256 = Sha256Digest::from_file(root.resolve(&masks.r_relpath)?)?;
        let mut geometry: BTreeMap<u16, ([u32; 4], [u32; 2])> = BTreeMap::new();
        for (i, &label) in buffers.r.iter().enumerate().filter(|(_, v)| **v != 0) {
            let x = (i % page.width as usize) as u32;
            let y = (i / page.width as usize) as u32;
            let (bounds, _) = geometry.entry(label).or_insert(([x, y, x, y], [x, y]));
            bounds[0] = bounds[0].min(x);
            bounds[2] = bounds[2].max(x);
            bounds[3] = y;
        }
        for (b, _) in geometry.values_mut() {
            b[2] = b[2] - b[0] + 1;
            b[3] = b[3] - b[1] + 1;
        }
        Ok(Self {
            membership: region_membership_hashes(&buffers.r),
            masks,
            regions,
            geometry,
            labels_sha256,
        })
    }

    pub(crate) fn scope_is_current(&self, scope: &AnchorScope) -> ColorizerResult<bool> {
        let mut expected = self.scope(scope.target.label)?;
        if scope.membership_sha256.is_none() {
            // Earlier scopes authenticate the entire label raster instead.
            expected.membership_sha256 = None;
        }
        Ok(&expected == scope)
    }

    pub(crate) fn scope(&self, label: u16) -> ColorizerResult<AnchorScope> {
        let (bounds, interior) = *self
            .geometry
            .get(&label)
            .ok_or_else(|| invalid("unknown region label for current mask"))?;
        Ok(AnchorScope {
            membership_sha256: self.membership.get(&label).cloned(),
            page_id: self.masks.page_id.clone(),
            source_sha256: self.masks.source_sha256.clone(),
            mask_rev: self.masks.revision,
            mask_sha256: self.masks.mask_sha256.clone(),
            target: RegionTarget {
                label,
                bounds,
                interior,
                labels_relpath: self.masks.r_relpath.clone(),
                labels_sha256: self.labels_sha256.clone(),
            },
        })
    }
}

pub(crate) fn assignments(
    root: &WorkRoot,
    project: &Project,
    bible: &ColorBible,
    approved_cast: Option<&cast::ApprovedCast>,
    appearance: Option<(&str, &str)>,
) -> ColorizerResult<BTreeMap<PageId, RegionEvidence>> {
    let mut pages: BTreeMap<PageId, ScopedPage> = BTreeMap::new();
    // Release only exact former assignments, and only in memory until the transaction commits.
    let prior: Option<ColorBible> = optional(&path(root, crate::cmd_palette::PALETTE)?)?;
    if let Some(prior) = prior {
        for state in &prior.characters {
            for anchor in &state.anchors {
                let Some(scope) = &anchor.scope else {
                    continue;
                };
                let Some(old) = state.swatches.get(&anchor.swatch_key) else {
                    continue;
                };
                let Some(page) = project.pages.iter().find(|p| p.page_id == scope.page_id) else {
                    continue;
                };
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    pages.entry(page.page_id.clone())
                {
                    entry.insert(ScopedPage::load(root, page)?);
                }
                let label = anchor
                    .target_region_id
                    .as_str()
                    .parse::<u16>()
                    .map_err(|_| invalid("invalid former character region label"))?;
                let loaded = pages.get_mut(&page.page_id).expect("loaded page");
                // Numeric labels and color fields can be reused by a later manual assignment.
                let same_pixels = scope.source_sha256 == page.canonical_sha256
                    && (scope.target.labels_sha256 == loaded.labels_sha256
                        || scope
                            .membership_sha256
                            .as_ref()
                            .is_some_and(|old| loaded.membership.get(&label) == Some(old)));
                if same_pixels
                    && let Some(r) = loaded.regions.regions.iter_mut().find(|r| r.label == label)
                    && r.resolved
                    && r.character_id.as_ref() == Some(&state.character_id)
                    && r.state_id.as_ref() == Some(&state.state_id)
                    && r.swatch_key.as_ref() == Some(&anchor.swatch_key)
                    && r.srgb == Some(old.srgb)
                {
                    r.resolved = false;
                    r.character_id = None;
                    r.state_id = None;
                    r.swatch_key = None;
                    r.srgb = None;
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut verified = BTreeMap::<Sha256Digest, MeasuredPatch>::new();
    for state in &bible.characters {
        let approval = approved_cast.filter(|_| {
            appearance.is_none_or(|(c, s)| c == state.character_id && s == state.state_id)
        });
        let mut approved_image = None;
        for swatch in state.swatches.values() {
            for m in &swatch.materials {
                let measured = match verified.entry(m.patch_sha256.clone()) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        let rel = format!("references/material-{}.png", m.patch_sha256);
                        let (img, hash) = colorizer_io::read_character_image(&path(root, &rel)?)?;
                        if hash != m.patch_sha256 {
                            return Err(ColorizerError::DigestMismatch(rel));
                        }
                        let (color, metrics) = colorizer_vision::measure_material(&img)?;
                        e.insert(MeasuredPatch {
                            dimensions: [img.width(), img.height()],
                            sample_count: color.sample_count,
                            srgb: color.srgb,
                            metrics,
                            pixels: approved_cast.is_some().then(|| PixelEvidence::new(&img)),
                        })
                    }
                };
                if measured.dimensions != [m.source_crop[2], m.source_crop[3]]
                    || measured.sample_count != m.sample_count
                    || measured.srgb != m.srgb
                    || measured.metrics != [m.luma_range, m.chroma_range, m.mean_luma_step]
                {
                    return Err(ColorizerError::Conflict(
                        "material measurements differ from patch".into(),
                    ));
                }
                if let Some(cast) = approval
                    && let Some(source) =
                        cast.material_source(&state.character_id, &state.state_id, m)?
                {
                    verify_approved_crop(root, source, m, measured, &mut approved_image)?;
                }
            }
        }
        for anchor in &state.anchors {
            let Some(scope) = &anchor.scope else {
                continue;
            };
            let page = project
                .pages
                .iter()
                .find(|p| p.page_id == scope.page_id)
                .ok_or_else(|| invalid("unknown anchor page"))?;
            if let std::collections::btree_map::Entry::Vacant(entry) =
                pages.entry(scope.page_id.clone())
            {
                entry.insert(ScopedPage::load(root, page)?);
            }
            let loaded = pages.get_mut(&scope.page_id).expect("loaded page");
            if !loaded.scope_is_current(scope)? {
                return Err(invalid("stale material target geometry"));
            }
            let regions = &mut loaded.regions;
            if !seen.insert((&scope.page_id, &anchor.target_region_id)) {
                return Err(ColorizerError::Conflict(
                    "multiple character anchors for one region".into(),
                ));
            }
            let label = anchor
                .target_region_id
                .as_str()
                .parse::<u16>()
                .map_err(|_| invalid("invalid character region label"))?;
            let r = regions
                .regions
                .iter_mut()
                .find(|r| r.label == label)
                .ok_or_else(|| invalid("missing character region label"))?;
            let swatch = state
                .swatches
                .get(&anchor.swatch_key)
                .ok_or_else(|| invalid("missing character swatch"))?;
            if r.resolved
                && (r.character_id.as_ref() != Some(&state.character_id)
                    || r.state_id.as_ref() != Some(&state.state_id)
                    || r.swatch_key.as_ref() != Some(&anchor.swatch_key)
                    || r.srgb != Some(swatch.srgb))
            {
                return Err(ColorizerError::Conflict(
                    "region already has another approved color assignment".into(),
                ));
            }
            r.resolved = true;
            r.character_id = Some(state.character_id.clone());
            r.state_id = Some(state.state_id.clone());
            r.swatch_key = Some(anchor.swatch_key.clone());
            r.srgb = Some(swatch.srgb);
        }
    }
    Ok(pages
        .into_iter()
        .map(|(id, loaded)| (id, loaded.regions))
        .collect())
}

struct MeasuredPatch {
    dimensions: [u32; 2],
    sample_count: u64,
    srgb: [u8; 3],
    metrics: [u8; 3],
    pixels: Option<PixelEvidence>,
}

#[derive(PartialEq, Eq)]
struct PixelEvidence {
    color: image::ColorType,
    sha256: Sha256Digest,
}

impl PixelEvidence {
    fn new(img: &image::DynamicImage) -> Self {
        Self {
            color: img.color(),
            sha256: Sha256Digest::from_bytes(img.as_bytes()),
        }
    }
}

fn verify_approved_crop(
    root: &WorkRoot,
    source: &cast::Image,
    material: &MaterialSample,
    measured: &MeasuredPatch,
    approved_image: &mut Option<image::DynamicImage>,
) -> ColorizerResult<()> {
    let raster = match approved_image {
        Some(image) => image,
        None => {
            let (image, sha256) = colorizer_io::read_character_image(&root.resolve(&source.path)?)?;
            if sha256 != source.sha256 {
                return Err(ColorizerError::DigestMismatch(source.path.to_string()));
            }
            approved_image.insert(image)
        }
    };
    let [x, y, width, height] = material.source_crop;
    let expected = PixelEvidence::new(&raster.crop_imm(x, y, width, height));
    if measured.pixels.as_ref() != Some(&expected) {
        return Err(ColorizerError::DigestMismatch(format!(
            "approved source crop for {}",
            material.ref_id
        )));
    }
    Ok(())
}
