use crate::{ColorizerError, ColorizerResult, PageId, Sha256Digest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleMode {
    SourceTonePreserving,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleLock {
    #[serde(default = "crate::document::default_schema_version")]
    pub schema_version: u32,
    pub revision: u64,
    pub mode: StyleMode,
    pub line_preservation: bool,
    pub saturation_range: [f32; 2],
    pub temperature_bias: f32,
    pub shading_policy: String,
    pub texture_policy: String,
    pub highlight_policy: String,
    pub background_policy: String,
    #[serde(default)]
    pub calibration_pages: Vec<PageId>,
    pub content_sha256: Sha256Digest,
}
impl StyleLock {
    pub fn calculate_digest(&self) -> ColorizerResult<Sha256Digest> {
        let mut value = serde_json::to_value(self)?;
        if let Some(object) = value.as_object_mut() {
            object.remove("content_sha256");
        }
        Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&value)?))
    }
    pub fn validate(&self) -> ColorizerResult<()> {
        crate::document::check_schema(self.schema_version)?;
        let [low, high] = self.saturation_range;
        if self.revision == 0
            || !self.line_preservation
            || !(0.0..=1.0).contains(&low)
            || !(low..=1.0).contains(&high)
            || !(-1.0..=1.0).contains(&self.temperature_bias)
        {
            return Err(ColorizerError::Validation("invalid style limits".into()));
        }
        if self.calculate_digest()? != self.content_sha256 {
            return Err(ColorizerError::DigestMismatch("style lock".into()));
        }
        Ok(())
    }
}
