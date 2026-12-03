//! Bind material colors to the approved color image for each cast appearance.
//!
//! The exact approved-rendition check adapts Builder's cast_gate.rs at
//! 7fd01562e6e60054e4f363cf83277f49b77faf5a, copyright Kiaro Sama, GPL-3.0-or-later.

use super::{Appearance, ApprovalPacket, Image, Sheet};
use crate::{ColorBible, ColorizerError, ColorizerResult, MaterialSample, Sha256Digest};

pub struct ApprovedCast(pub(super) ApprovalPacket);

impl ApprovedCast {
    pub fn packet_sha256(&self) -> &Sha256Digest {
        &self.0.packet_sha256
    }

    /// Return the approved sheet, or None for a declared non-cast prop.
    pub fn sheet_for(&self, character_id: &str, state_id: &str) -> ColorizerResult<Option<&Sheet>> {
        let body = &self.0.body;
        if let Some(record) = body
            .sheets
            .iter()
            .find(|row| row.sheet.character_id == character_id && row.sheet.state_id == state_id)
        {
            return Ok(Some(&record.sheet));
        }
        if body
            .non_cast_props
            .binary_search(&Appearance::new(character_id, state_id))
            .is_ok()
        {
            return Ok(None);
        }
        Err(ColorizerError::MissingArtifact(format!(
            "approved cast appearance or non-cast prop {character_id}:{state_id}. Update the roster, register the required cast sheet, and accept the new packet"
        )))
    }

    /// Identify the approved source image for a material crop.
    /// An explicitly selected non-cast prop can use its own material source.
    pub fn material_source(
        &self,
        character_id: &str,
        state_id: &str,
        material: &MaterialSample,
    ) -> ColorizerResult<Option<&Image>> {
        if let Some(sheet) = self.sheet_for(character_id, state_id)? {
            if material.source_sha256 != sheet.image.sha256 {
                return Err(ColorizerError::DigestMismatch(format!(
                    "approved color sheet for {character_id}:{state_id}"
                )));
            }
            if !sheet
                .views
                .iter()
                .any(|view| contains(view.rect, material.source_crop))
            {
                return Err(ColorizerError::Validation(format!(
                    "material crop for {character_id}:{state_id} must fit in one approved view"
                )));
            }
            return Ok(Some(&sheet.image));
        }
        Ok(None)
    }

    /// Check the source identity and geometry of the image-derived swatches in a palette.
    pub fn validate_palette(&self, bible: &ColorBible) -> ColorizerResult<()> {
        for state in &bible.characters {
            for material in state.swatches.values().flat_map(|swatch| &swatch.materials) {
                self.material_source(&state.character_id, &state.state_id, material)?;
            }
        }
        Ok(())
    }
}

fn contains([vx, vy, vw, vh]: [u32; 4], [x, y, w, h]: [u32; 4]) -> bool {
    w != 0
        && h != 0
        && x.checked_sub(vx)
            .and_then(|dx| dx.checked_add(w))
            .is_some_and(|end| end <= vw)
        && y.checked_sub(vy)
            .and_then(|dy| dy.checked_add(h))
            .is_some_and(|end| end <= vh)
}
