//! User-assigned character material evidence and page-specific palette anchors.
use crate::{ColorizerError, ColorizerResult, MaskSet, Page, PageId, Sha256Digest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialSample {
    pub ref_id: String,
    pub source_sha256: Sha256Digest,
    pub patch_sha256: Sha256Digest,
    pub source_crop: [u32; 4],
    pub srgb: [u8; 3],
    pub sample_count: u64,
    pub luma_range: u8,
    pub chroma_range: u8,
    pub mean_luma_step: u8,
}

pub fn material_reference_id(
    character: &str,
    state: &str,
    part: &str,
    source: &Sha256Digest,
    crop: [u32; 4],
) -> ColorizerResult<String> {
    let id = Sha256Digest::from_bytes(&serde_json::to_vec(&(
        character, state, part, source, crop,
    ))?);
    Ok(format!("material-{id}"))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionTarget {
    pub label: u16,
    pub bounds: [u32; 4],
    pub interior: [u32; 2],
    pub labels_relpath: crate::RelativeWorkPath,
    pub labels_sha256: Sha256Digest,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership_sha256: Option<Sha256Digest>,
    pub target: RegionTarget,
    pub page_id: PageId,
    pub source_sha256: Sha256Digest,
    pub mask_rev: u64,
    pub mask_sha256: Sha256Digest,
}

impl AnchorScope {
    pub fn validate(&self, page: &Page, masks: &MaskSet) -> ColorizerResult<()> {
        if self.target.labels_relpath != masks.r_relpath
            || self.page_id != page.page_id
            || masks.page_id != page.page_id
            || self.source_sha256 != page.canonical_sha256
            || masks.source_sha256 != self.source_sha256
            || self.mask_rev != masks.revision
            || page.mask_rev != Some(self.mask_rev)
            || self.mask_sha256 != masks.mask_sha256
        {
            return Err(ColorizerError::Conflict(format!(
                "stale character region on {}",
                page.page_id
            )));
        }
        Ok(())
    }
}
