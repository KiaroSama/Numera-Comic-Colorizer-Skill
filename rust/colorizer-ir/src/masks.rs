use crate::{
    ColorMode, ColorizerError, ColorizerResult, Page, PageId, RelativeWorkPath, Sha256Digest,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_p_relpath: Option<RelativeWorkPath>,
    pub e_relpath: RelativeWorkPath,
    pub u_relpath: RelativeWorkPath,
    pub a_relpath: RelativeWorkPath,
    pub r_relpath: RelativeWorkPath,
    pub coverage: MaskCoverageStats,
    pub mask_sha256: Sha256Digest,
}

/// Hashes decoded masks in P, E, U, A order, then region labels and optional automatic protection.
pub fn mask_digest(
    page: &Page,
    revision: u64,
    planes: [&[u8]; 4],
    labels: &[u16],
    auto_p: Option<&[u8]>,
) -> ColorizerResult<Sha256Digest> {
    if let Some(auto_p) = auto_p
        && (auto_p.len() != planes[0].len()
            || auto_p
                .iter()
                .zip(planes[0])
                .any(|(&auto, &protected)| auto != 0 && (auto != 255 || protected == 0)))
    {
        return Err(ColorizerError::Validation(
            "automatic protection must be a binary subset of protection".into(),
        ));
    }
    let mut label_hash = Sha256::new();
    let mut bytes = [0; 8192];
    for chunk in labels.chunks(bytes.len() / 2) {
        let bytes = &mut bytes[..chunk.len() * 2];
        for (label, dest) in chunk.iter().zip(bytes.as_chunks_mut::<2>().0) {
            *dest = label.to_le_bytes();
        }
        label_hash.update(bytes);
    }
    let labels = label_hash
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    let base = Sha256Digest::from_bytes(&serde_json::to_vec(&(
        &page.page_id,
        &page.canonical_sha256,
        revision,
        page.width,
        page.height,
        planes.map(Sha256Digest::from_bytes),
        labels,
    ))?);
    match auto_p {
        Some(bytes) => Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&(
            base,
            Sha256Digest::from_bytes(bytes),
        ))?)),
        None => Ok(base),
    }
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
