//! Check numeric palette anchors against the accepted mask revision of their page.
use crate::store::{optional_json, path, read_json};
use colorizer_ir::{
    ColorBible, ColorizerError, ColorizerResult, MaskSet, Page, PageId, RegionColorMapping,
    RegionId, SCHEMA_VERSION, Sha256Digest, WorkRoot,
};
use serde::Deserialize;
use std::collections::BTreeMap;

// Read the region-evidence fields needed by the host without a dependency on
// the downstream review crate. Region bounds and review findings belong to QA.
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
    resolved: bool,
    character_id: Option<String>,
    state_id: Option<String>,
    swatch_key: Option<String>,
    srgb: Option<[u8; 3]>,
}

fn numeric(id: &RegionId) -> bool {
    id.as_str().bytes().all(|b| b.is_ascii_digit())
}

pub(crate) struct CurrentRegions(BTreeMap<u16, Binding>);

impl CurrentRegions {
    pub(crate) fn load(
        root: &WorkRoot,
        page: &Page,
        bible: &ColorBible,
    ) -> ColorizerResult<Option<Self>> {
        if !bible
            .characters
            .iter()
            .flat_map(|c| &c.anchors)
            .any(|a| numeric(&a.target_region_id))
        {
            return Ok(None);
        }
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
        Ok(Some(Self(rows)))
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
            .and_then(|id| self.0.get(&id))
            .is_some_and(|row| {
                row.resolved
                    && row.character_id == mapping.character_id
                    && row.state_id == mapping.state_id
                    && row.swatch_key.as_ref() == Some(&mapping.swatch_key)
                    && row.srgb == Some(mapping.srgb)
            })
    }
}
