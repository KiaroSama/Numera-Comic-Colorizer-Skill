//! Provider-neutral detector proposals. Coordinates refer to the canonical PNG.
use crate::{MaskBuffers, flatting::validate_labels};
use colorizer_ir::{
    ColorizerError, ColorizerResult, MaskSet, PageId, SCHEMA_VERSION, Sha256Digest,
};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetectionManifest {
    pub schema_version: u32,
    pub page_id: PageId,
    pub source_sha256: Sha256Digest,
    pub mask_sha256: Sha256Digest,
    pub width: u32,
    pub height: u32,
    pub detections: Vec<ExternalDetection>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalDetection {
    Bubble { bounds: [u32; 4] },
    TextBubble { bounds: [u32; 4] },
    TextFree { bounds: [u32; 4] },
    UncertainRegion { runs: Vec<[u32; 3]> },
}

impl DetectionManifest {
    /// Each detection only moves editable samples to U. Validate all geometry
    /// and cumulative work before touching the caller's buffers.
    pub fn apply(
        &self,
        current: &MaskSet,
        masks: &mut MaskBuffers,
    ) -> ColorizerResult<BTreeSet<u16>> {
        let n = validate_labels(masks)?;
        if self.schema_version != SCHEMA_VERSION {
            return Err(ColorizerError::SchemaVersion(self.schema_version));
        }
        if self.page_id != current.page_id
            || self.source_sha256 != current.source_sha256
            || self.mask_sha256 != current.mask_sha256
            || (self.width, self.height) != (current.width, current.height)
            || (self.width, self.height) != (masks.width, masks.height)
        {
            return Err(ColorizerError::Validation(
                "detector input is stale or in a different coordinate system".into(),
            ));
        }
        let mut work = 0u64;
        self.rectangles(|[x, y, w, h]| {
            if w == 0
                || h == 0
                || x.checked_add(w).is_none_or(|r| r > self.width)
                || y.checked_add(h).is_none_or(|b| b > self.height)
            {
                return Err(ColorizerError::Validation(
                    "detector geometry falls outside the source".into(),
                ));
            }
            work += u64::from(w) * u64::from(h);
            if work > 8 * n as u64 {
                return Err(ColorizerError::BudgetExhausted(
                    "detector overlap exceeds eight page areas".into(),
                ));
            }
            Ok(())
        })?;
        let mut changed = BTreeSet::new();
        self.rectangles(|[x, y, w, h]| {
            for row in y..y + h {
                let start = row as usize * self.width as usize + x as usize;
                for i in start..start + w as usize {
                    if masks.e[i] != 0 {
                        changed.insert(masks.r[i]);
                        masks.e[i] = 0;
                        masks.a[i] = 0;
                        masks.r[i] = 0;
                        masks.u[i] = 255;
                    }
                }
            }
            Ok(())
        })?;
        Ok(changed)
    }

    fn rectangles(
        &self,
        mut visit: impl FnMut([u32; 4]) -> ColorizerResult<()>,
    ) -> ColorizerResult<()> {
        for entry in &self.detections {
            match entry {
                ExternalDetection::Bubble { bounds }
                | ExternalDetection::TextBubble { bounds }
                | ExternalDetection::TextFree { bounds } => visit(*bounds)?,
                ExternalDetection::UncertainRegion { runs } => {
                    if runs.is_empty() {
                        return Err(ColorizerError::Validation(
                            "detector region has no runs".into(),
                        ));
                    }
                    for &[x, y, w] in runs {
                        visit([x, y, w, 1])?;
                    }
                }
            }
        }
        Ok(())
    }
}
