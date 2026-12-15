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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_artwork: Option<ArtworkCoverage>,
    pub mask_sha256: Sha256Digest,
}

/// Reviewer and exact inputs for one manually traced full-page illustration mask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkReview {
    pub page_id: PageId,
    pub source_sha256: Sha256Digest,
    pub prior_mask_sha256: Sha256Digest,
    pub mask_sha256: Sha256Digest,
    pub reviewer: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkCoverage {
    #[serde(flatten)]
    pub review: ArtworkReview,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried_from_mask_sha256: Option<Sha256Digest>,
    pub subject_pixels: u64,
    pub considered_pixels: u64,
    pub active_editable_pixels: u64,
}

pub const DEFAULT_EDITABLE_COVERAGE_FLOOR: f32 = 0.20;

impl ArtworkCoverage {
    pub fn editable_ratio(&self) -> f32 {
        self.active_editable_pixels as f32 / self.considered_pixels as f32
    }

    pub fn bind(&self, base: &Sha256Digest) -> ColorizerResult<Sha256Digest> {
        Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&(
            "reviewed-artwork-v1",
            base,
            self,
        ))?))
    }
}

impl MaskSet {
    pub fn artwork_path(&self) -> ColorizerResult<RelativeWorkPath> {
        RelativeWorkPath::new(format!(
            "masks/{}-{}-{}-artwork.png",
            self.page_id, self.revision, self.mask_sha256
        ))
    }

    pub fn verify_digest(&self, root: &crate::WorkRoot, base: Sha256Digest) -> ColorizerResult<()> {
        let actual = if let Some(coverage) = &self.reviewed_artwork {
            let path = root.resolve(&self.artwork_path()?)?;
            if path.metadata()?.len() > 32 * 1024 * 1024
                || Sha256Digest::from_bounded_file(path, 32 << 20)? != coverage.review.mask_sha256
            {
                return Err(ColorizerError::DigestMismatch(
                    "reviewed artwork PNG".into(),
                ));
            }
            coverage.bind(&base)?
        } else {
            base
        };
        if actual != self.mask_sha256 {
            return Err(ColorizerError::DigestMismatch(
                "mask rasters or coverage evidence".into(),
            ));
        }
        Ok(())
    }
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
