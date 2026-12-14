//! Bind reviewed colors and palette anchors to the accepted regions of their page.
use crate::store::{optional_json, path, read_bounded, read_json};
use colorizer_ir::{
    ColorBible, ColorizerError, ColorizerResult, MaskSet, Page, PageId, RegionColorMapping,
    RegionId, RegionTarget, RelativeWorkPath, ReviewStatus, SCHEMA_VERSION, Sha256Digest, WorkRoot,
};
use image::{DynamicImage, ImageDecoder, codecs::png::PngDecoder};
use serde::Deserialize;
use std::{collections::BTreeMap, io::Cursor};

// Read the region-evidence fields needed by the host without a dependency on
// the downstream review crate. Review findings remain the responsibility of QA.
#[derive(Deserialize)]
struct Evidence {
    schema_version: u32,
    page_id: PageId,
    mask_rev: u64,
    mask_sha256: Option<Sha256Digest>,
    regions: Vec<Binding>,
}

#[derive(Deserialize)]
struct Binding {
    label: u16,
    bounds: [u32; 4],
    resolved: bool,
    character_id: Option<String>,
    state_id: Option<String>,
    swatch_key: Option<String>,
    srgb: Option<[u8; 3]>,
}

fn numeric(id: &RegionId) -> bool {
    id.as_str().bytes().all(|b| b.is_ascii_digit())
}

pub(crate) struct CurrentRegions {
    rows: BTreeMap<u16, Binding>,
    masks: MaskSet,
}

impl CurrentRegions {
    pub(crate) fn load(root: &WorkRoot, page: &Page) -> ColorizerResult<Option<Self>> {
        let manifest = path(root, format!("masks/{}.json", page.page_id))?;
        let regions = path(root, format!("masks/{}.regions.json", page.page_id))?;
        let Some(masks) = optional_json::<MaskSet>(&manifest)? else {
            // Standalone exchange fixtures can declare a revision without local mask artifacts.
            if regions.try_exists()? {
                return Err(ColorizerError::MissingArtifact(
                    "current mask manifest".into(),
                ));
            }
            return Ok(None);
        };
        let evidence: Evidence = read_json(&regions)?;
        if masks.schema_version != SCHEMA_VERSION
            || evidence.schema_version != SCHEMA_VERSION
            || masks.page_id != page.page_id
            || masks.source_sha256 != page.canonical_sha256
            || (masks.width, masks.height) != (page.width, page.height)
            || Some(masks.revision) != page.mask_rev
            || evidence.page_id != page.page_id
            || evidence.mask_rev != masks.revision
            || evidence.mask_sha256.as_ref() != Some(&masks.mask_sha256)
        {
            return Err(ColorizerError::Validation(
                "stale numeric region evidence for host job".into(),
            ));
        }
        let mut rows = BTreeMap::new();
        for row in evidence.regions {
            if row.label == 0 || rows.insert(row.label, row).is_some() {
                return Err(ColorizerError::Validation(
                    "invalid or duplicate numeric region binding".into(),
                ));
            }
        }
        Ok(Some(Self { rows, masks }))
    }

    pub(crate) fn allows(&self, mapping: &RegionColorMapping) -> bool {
        if !numeric(&mapping.region_id) {
            return true;
        }
        mapping
            .region_id
            .as_str()
            .parse::<u16>()
            .ok()
            .and_then(|id| self.rows.get(&id))
            .is_some_and(|row| {
                row.resolved
                    && row.character_id == mapping.character_id
                    && row.state_id == mapping.state_id
                    && row.swatch_key.as_ref() == Some(&mapping.swatch_key)
                    && row.srgb == Some(mapping.srgb)
            })
    }

    pub(crate) fn add_reviewed_colors(
        &self,
        root: &WorkRoot,
        page: &Page,
        bible: &ColorBible,
        mappings: &mut BTreeMap<RegionId, RegionColorMapping>,
    ) -> ColorizerResult<()> {
        if !self
            .rows
            .values()
            .any(|row| row.resolved && row.srgb.is_some())
        {
            return Ok(());
        }
        let targets = self.targets(root, page)?;
        for row in self.rows.values().filter(|row| row.resolved) {
            let Some(srgb) = row.srgb else { continue };
            let id = RegionId::new(row.label.to_string())?;
            let target = targets.get(&row.label).expect("checked region census");
            if let Some(mapping) = mappings.get_mut(&id) {
                // Legacy numeric anchors also need a location in newly prepared requests.
                if mapping.target.is_none() {
                    mapping.target = Some(target.clone());
                }
                continue;
            }
            let swatch_key = match (&row.character_id, &row.state_id, &row.swatch_key) {
                // A representation marker for reviewed direct RGB, not an invented palette entry.
                (None, None, None) => "manual-rgb".to_owned(),
                (Some(character), Some(state), Some(key)) => {
                    let swatch = bible
                        .characters
                        .iter()
                        .find(|c| &c.character_id == character && &c.state_id == state)
                        .and_then(|c| c.swatches.get(key));
                    if !swatch.is_some_and(|s| s.status == ReviewStatus::Approved && s.srgb == srgb)
                    {
                        return Err(ColorizerError::Validation(format!(
                            "region {} does not match an approved character-state swatch",
                            row.label
                        )));
                    }
                    key.clone()
                }
                _ => {
                    return Err(ColorizerError::Validation(format!(
                        "region {} character, state, and swatch must be recorded together",
                        row.label
                    )));
                }
            };
            mappings.insert(
                id.clone(),
                RegionColorMapping {
                    region_id: id,
                    target: Some(target.clone()),
                    character_id: row.character_id.clone(),
                    state_id: row.state_id.clone(),
                    swatch_key,
                    srgb,
                    // A reviewed color alone does not establish a reference crop or material choice.
                    materials: Vec::new(),
                    selected_material_ref_id: None,
                },
            );
        }
        Ok(())
    }

    fn targets(
        &self,
        root: &WorkRoot,
        page: &Page,
    ) -> ColorizerResult<BTreeMap<u16, RegionTarget>> {
        let masks = &self.masks;
        let size = (masks.width, masks.height);
        if size.0 == 0
            || size.1 == 0
            || u64::from(size.0) * u64::from(size.1) > PIXEL_LIMIT
            || !masks.r_relpath.as_str().starts_with("masks/")
        {
            return Err(ColorizerError::Validation(
                "invalid host region raster geometry".into(),
            ));
        }
        let (labels, digest) = raster(root, &masks.r_relpath, size, 16)?;
        let DynamicImage::ImageLuma16(labels) = labels else {
            return Err(ColorizerError::Validation(
                "host region IDs require grayscale PNG16".into(),
            ));
        };
        // Bounds alone cannot establish unchanged label membership. Verify the accepted
        // mask revision even when this public host API has no CLI preflight callback.
        {
            let plane = |path: &RelativeWorkPath| match raster(root, path, size, 8)?.0 {
                DynamicImage::ImageLuma8(image) => Ok(image.into_raw()),
                _ => Err(ColorizerError::Validation(
                    "host protection masks require grayscale PNG8".into(),
                )),
            };
            let p = plane(&masks.p_relpath)?;
            let e = plane(&masks.e_relpath)?;
            let u = plane(&masks.u_relpath)?;
            let a = plane(&masks.a_relpath)?;
            let auto = masks.auto_p_relpath.as_ref().map(plane).transpose()?;
            let base = colorizer_ir::mask_digest(
                page,
                masks.revision,
                [&p, &e, &u, &a],
                labels.as_raw(),
                auto.as_deref(),
            )?;
            masks.verify_digest(root, base)?;
        }
        let mut targets = BTreeMap::<u16, RegionTarget>::new();
        for (x, y, pixel) in labels.enumerate_pixels().filter(|(_, _, p)| p[0] != 0) {
            let t = targets.entry(pixel[0]).or_insert_with(|| RegionTarget {
                label: pixel[0],
                bounds: [x, y, 1, 1],
                interior: [x, y],
                labels_relpath: masks.r_relpath.clone(),
                labels_sha256: digest.clone(),
            });
            let right = (t.bounds[0] + t.bounds[2] - 1).max(x);
            t.bounds[0] = t.bounds[0].min(x);
            t.bounds[2] = right - t.bounds[0] + 1;
            t.bounds[3] = y - t.bounds[1] + 1;
        }
        if targets.len() != self.rows.len()
            || self.rows.iter().any(|(label, row)| {
                targets
                    .get(label)
                    .is_none_or(|target| target.bounds != row.bounds)
            })
        {
            return Err(ColorizerError::Validation(
                "host region bounds or labels differ from the current raster".into(),
            ));
        }
        Ok(targets)
    }
}

const PIXEL_LIMIT: u64 = 64 * 1024 * 1024;

fn raster(
    root: &WorkRoot,
    path: &RelativeWorkPath,
    size: (u32, u32),
    depth: u8,
) -> ColorizerResult<(DynamicImage, Sha256Digest)> {
    let bytes = read_bounded(&root.resolve(path)?, 256 * 1024 * 1024)?;
    // PNG decoders expand sub-byte grayscale; inspect native samples before conversion.
    if bytes.get(24..26) != Some(&[depth, 0]) {
        return Err(ColorizerError::Validation(format!(
            "host masks require native grayscale PNG{depth}"
        )));
    }
    let digest = Sha256Digest::from_bytes(&bytes);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(8 * PIXEL_LIMIT);
    let invalid = |e| ColorizerError::Validation(format!("host region PNG: {e}"));
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(invalid)?;
    if decoder.dimensions() != size {
        return Err(ColorizerError::Validation(
            "host mask dimensions differ from the page".into(),
        ));
    }
    if decoder.is_apng().map_err(invalid)? {
        return Err(ColorizerError::Validation(
            "host masks require a still PNG image".into(),
        ));
    }
    Ok((
        DynamicImage::from_decoder(decoder).map_err(invalid)?,
        digest,
    ))
}
