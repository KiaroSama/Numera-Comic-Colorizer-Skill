//! Evidence for restoring color to visibly illustrated samples in a detector's uncertain area.
use crate::{cmd_masks::read_override_image, files::invalid};
use colorizer_ir::{ColorizerError, ColorizerResult, MaskSet, Sha256Digest};
use image::DynamicImage;
use serde::Deserialize;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceImage {
    png: PathBuf,
    sha256: Sha256Digest,
}

impl EvidenceImage {
    fn bytes(&self, label: &str, base: &Path, max_bytes: u64) -> ColorizerResult<Vec<u8>> {
        let bytes = read_override_image(label, &self.png, base, max_bytes)?;
        if Sha256Digest::from_bytes(&bytes) != self.sha256 {
            return Err(ColorizerError::DigestMismatch(label.to_owned()));
        }
        Ok(bytes)
    }

    fn plane(&self, label: &str, base: &Path, mask: &MaskSet) -> ColorizerResult<Vec<u8>> {
        let values = colorizer_vision::decode_gray_plane(
            label,
            &self.bytes(label, base, 32 << 20)?,
            mask.width,
            mask.height,
        )?;
        if values.iter().any(|&v| v != 0 && v != 255) {
            return Err(invalid(format!("{label} must contain only 0 and 255")));
        }
        Ok(values)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UncertaintyReview {
    source_sha256: Sha256Digest,
    mask_sha256: Sha256Digest,
    guide: EvidenceImage,
    illustration: EvidenceImage,
    support: EvidenceImage,
    keep: EvidenceImage,
    reviewer: String,
    reason: String,
}

impl UncertaintyReview {
    pub(crate) fn validate(
        &self,
        base: &Path,
        current: &MaskSet,
        source: &DynamicImage,
        previous_u: &[u8],
        proposed_e: &[u8],
        existing_reason: Option<&str>,
    ) -> ColorizerResult<String> {
        if self.source_sha256 != current.source_sha256 || self.mask_sha256 != current.mask_sha256 {
            return Err(invalid(
                "reviewed uncertainty belongs to another source or mask revision",
            ));
        }
        let reviewer = self.reviewer.trim();
        let reason = self.reason.trim();
        if reviewer.is_empty() || reason.is_empty() || reviewer.len() > 128 || reason.len() > 1024 {
            return Err(invalid(
                "reviewed uncertainty requires a reviewer and an inspection reason",
            ));
        }
        let illustration = self
            .illustration
            .plane("reviewed illustration", base, current)?;
        let support = self
            .support
            .plane("registered color support", base, current)?;
        let keep = self.keep.plane("editorial protection", base, current)?;
        if previous_u.len() != illustration.len() || proposed_e.len() != illustration.len() {
            return Err(invalid(
                "reviewed uncertainty plane dimensions do not match the page",
            ));
        }
        let bytes = self
            .guide
            .bytes("registered color guide", base, 128 << 20)?;
        colorizer_vision::still::inspect_still(&bytes, image::ImageFormat::Png)?;
        let mut reader =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(current.width);
        limits.max_image_height = Some(current.height);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let guide = reader
            .decode()
            .map_err(|error| invalid(format!("registered guide PNG: {error}")))?;
        if (guide.width(), guide.height()) != (current.width, current.height) {
            return Err(invalid(
                "registered guide must be in the destination page coordinates",
            ));
        }
        let source = source.to_rgba16();
        let guide = guide.into_rgba16();
        let mut released = 0usize;
        for (i, (&old, &new)) in previous_u.iter().zip(proposed_e).enumerate() {
            if old == 0 || new == 0 {
                continue;
            }
            let original = &source.as_raw()[4 * i..4 * i + 4];
            let color = &guide.as_raw()[4 * i..4 * i + 4];
            let [r, g, b, alpha] = [color[0], color[1], color[2], color[3]];
            if illustration[i] == 0
                || support[i] == 0
                || keep[i] != 0
                || original[..3].iter().copied().max().unwrap_or(0) <= 32 * 257
                || original[3] != u16::MAX
                || alpha != u16::MAX
                || r.max(g).max(b) - r.min(g).min(b) < 2 * 257
            {
                return Err(invalid(format!(
                    "unverified uncertain artwork at ({}, {})",
                    i % current.width as usize,
                    i / current.width as usize
                )));
            }
            released += 1;
        }
        if released == 0 {
            return Err(invalid(
                "reviewed uncertainty did not resolve any guided artwork",
            ));
        }
        Ok(format!(
            "{}Reviewed uncertain artwork: {reason} (reviewer={reviewer}, samples={released}, source={}, parent_mask={}, guide={}, illustration={}, support={}, keep={}).",
            existing_reason.map_or_else(String::new, |s| format!("{s} ")),
            self.source_sha256,
            self.mask_sha256,
            self.guide.sha256,
            self.illustration.sha256,
            self.support.sha256,
            self.keep.sha256
        ))
    }
}
