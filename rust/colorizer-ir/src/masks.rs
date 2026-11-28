use crate::{ColorMode, PageId, RelativeWorkPath, Sha256Digest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskCoverageStats {
    pub total_pixels: u64,
    pub protected_pixels: u64,
    pub editable_pixels: u64,
    pub uncertain_pixels: u64,
    pub protected_ratio: f32,
    pub editable_ratio: f32,
    pub uncertain_ratio: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskSet {
    #[serde(default = "crate::document::default_schema_version")]
    pub schema_version: u32,
    pub page_id: PageId,
    pub revision: u64,
    pub source_sha256: Sha256Digest,
    pub width: u32,
    pub height: u32,
    pub p_relpath: RelativeWorkPath,
    pub e_relpath: RelativeWorkPath,
    pub u_relpath: RelativeWorkPath,
    pub a_relpath: RelativeWorkPath,
    pub r_relpath: RelativeWorkPath,
    pub coverage: MaskCoverageStats,
    pub mask_sha256: Sha256Digest,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorLayer {
    pub page_id: PageId,
    pub revision: u64,
    pub mode: ColorMode,
    pub algorithm_version: String,
    pub source_sha256: Sha256Digest,
    pub mask_rev: u64,
    pub palette_rev: u64,
    pub style_rev: u64,
    pub scene_rev: u64,
    pub field_relpath: RelativeWorkPath,
    pub alpha_relpath: RelativeWorkPath,
    pub layer_sha256: Sha256Digest,
}
