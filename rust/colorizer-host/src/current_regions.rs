//! Bind reviewed colors and palette anchors to the accepted regions of their page.
use crate::store::{optional_json, path, read_json};
use colorizer_ir::{
    AnchorScope, CharacterState, ColorizerError, ColorizerResult, MaskSet, Page, PageId,
    RegionColorMapping, RegionId, RegionTarget, ReviewStatus, SCHEMA_VERSION, Sha256Digest,
    WorkRoot,
};
use serde::Deserialize;
use std::collections::BTreeMap;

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
    targets: BTreeMap<u16, RegionTarget>,
    membership: BTreeMap<u16, Sha256Digest>,
}

impl CurrentRegions {
    pub(crate) fn load(
        root: &WorkRoot,
        project: &colorizer_ir::Project,
        page: &Page,
    ) -> ColorizerResult<Option<Self>> {
        let manifest = path(root, format!("masks/{}.json", page.page_id))?;
        let regions = path(root, format!("masks/{}.regions.json", page.page_id))?;
        let Some(masks) = optional_json::<MaskSet>(&manifest)? else {
            // Standalone exchange fixtures can declare a revision without local mask artifacts.
            if (project.scene_context_rev.is_some() && page.mask_rev.is_some())
                || regions.try_exists()?
            {
                return Err(ColorizerError::MissingArtifact(
                    "current mask manifest".into(),
                ));
            }
            return Ok(None);
        };
        let evidence: Evidence = read_json(&regions)?;
        if evidence.schema_version != SCHEMA_VERSION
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
            if row.resolved && row.srgb.is_none() {
                return Err(ColorizerError::Validation(format!(
                    "resolved region {} has no reviewed RGB color",
                    row.label
                )));
            }
            if row.label == 0 || rows.insert(row.label, row).is_some() {
                return Err(ColorizerError::Validation(
                    "invalid or duplicate numeric region binding".into(),
                ));
            }
        }
        // Check even an empty manifest. Missing rows cannot turn a page into a palette-only job.
        let (buffers, labels_sha256) =
            colorizer_vision::masks::load_verified_masks(root, page, &masks)?;
        let targets = colorizer_vision::region_targets(&buffers, &masks.r_relpath, &labels_sha256)?;
        if targets.len() != rows.len()
            || rows.iter().any(|(label, row)| {
                targets
                    .get(label)
                    .is_none_or(|target| target.bounds != row.bounds)
            })
        {
            return Err(ColorizerError::Validation(
                "host region bounds or labels differ from the current raster".into(),
            ));
        }
        let membership = colorizer_ir::region_membership_hashes(&buffers.r);
        Ok(Some(Self {
            rows,
            masks,
            targets,
            membership,
        }))
    }

    pub(crate) fn validate_scope(
        &self,
        page: &Page,
        scope: &AnchorScope,
        id: &RegionId,
    ) -> ColorizerResult<()> {
        scope.validate(page, &self.masks)?;
        let label = scope.target.label;
        if label.to_string() != id.as_str()
            || self.targets.get(&label) != Some(&scope.target)
            || scope
                .membership_sha256
                .as_ref()
                .is_some_and(|digest| self.membership.get(&label) != Some(digest))
        {
            return Err(ColorizerError::Conflict(
                "stale character target geometry or membership".into(),
            ));
        }
        Ok(())
    }

    /// Coalesce unscoped numeric aliases before the caller checks collisions.
    /// A legacy palette can spell the same label as both "1" and "01".
    pub(crate) fn bind_anchor(&self, mapping: &mut RegionColorMapping) -> ColorizerResult<bool> {
        if !numeric(&mapping.region_id) {
            return Ok(true);
        }
        let Ok(label) = mapping.region_id.as_str().parse::<u16>() else {
            return Ok(false);
        };
        mapping.region_id = RegionId::new(label.to_string())?;
        Ok(self.rows.get(&label).is_some_and(|row| {
            row.resolved
                && row.character_id == mapping.character_id
                && row.state_id == mapping.state_id
                && row.swatch_key.as_ref() == Some(&mapping.swatch_key)
                && row.srgb == Some(mapping.srgb)
        }))
    }

    pub(crate) fn add_reviewed_colors(
        &self,
        characters: &[CharacterState],
        mappings: &mut BTreeMap<RegionId, RegionColorMapping>,
    ) -> ColorizerResult<()> {
        for row in self.rows.values().filter(|row| row.resolved) {
            let srgb = row.srgb.ok_or_else(|| {
                ColorizerError::Validation(format!("missing RGB for region {}", row.label))
            })?;
            let id = RegionId::new(row.label.to_string())?;
            let target = self.targets.get(&row.label).ok_or_else(|| {
                ColorizerError::MissingArtifact(format!("target for region {}", row.label))
            })?;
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
                    let swatch = characters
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
}
