use std::{collections::BTreeMap, path::Path};

use colorizer_ir::{ColorizerError, ColorizerResult, DefectCode, FindingSeverity};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

pub(crate) const BUILTIN: &[u8] = include_bytes!("../../../config/qa-policy.json");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaPolicy {
    pub policy_version: String,
    pub calibration_note: String,
    pub thresholds: QaThresholds,
    #[serde(deserialize_with = "defect_map")]
    pub defects: BTreeMap<String, DefectPolicy>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefectPolicy {
    pub severity: FindingSeverity,
    pub unit: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Threshold {
    pub value: f64,
    pub unit: String,
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaThresholds {
    pub max_protected_changed_pixels: Threshold,
    pub max_novel_chroma_edge_ratio: Threshold,
    pub max_color_bleed_outside_region_ratio: Threshold,
    pub min_ink_contrast_visibility_ratio: Threshold,
    pub max_screentone_energy_drift_ratio: Threshold,
    pub max_palette_oklab_distance: Threshold,
}

const CODES: [DefectCode; 15] = [
    DefectCode::ProtectedPixelChanged,
    DefectCode::SourceMutated,
    DefectCode::BubbleMaskIncomplete,
    DefectCode::TextOrSfxTinted,
    DefectCode::InkDetailLost,
    DefectCode::ScreentoneChanged,
    DefectCode::ColorBleed,
    DefectCode::WrongCharacterState,
    DefectCode::PaletteDrift,
    DefectCode::StyleDrift,
    DefectCode::NewChromaContour,
    DefectCode::CropAlignmentFailed,
    DefectCode::ArtifactNotOriginal,
    DefectCode::StaleReceipt,
    DefectCode::RegionUnresolved,
];

impl QaPolicy {
    pub fn from_json(bytes: &[u8]) -> ColorizerResult<Self> {
        let policy: Self = serde_json::from_slice(bytes)?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn builtin() -> ColorizerResult<Self> {
        Self::from_json(BUILTIN)
    }

    pub fn load(path: impl AsRef<Path>) -> ColorizerResult<Self> {
        Self::from_json(&crate::files::read(
            path.as_ref(),
            crate::files::METADATA_LIMIT,
        )?)
    }

    pub fn validate(&self) -> ColorizerResult<()> {
        let invalid =
            || ColorizerError::Validation("invalid QA policy version, codes, or thresholds".into());
        if self.policy_version != "1.0.0"
            || self.calibration_note.trim().is_empty()
            || self.defects.len() != CODES.len()
        {
            return Err(invalid());
        }
        for code in CODES {
            let key = serde_json::to_value(code)?;
            let defect = key
                .as_str()
                .and_then(|name| self.defects.get(name))
                .ok_or_else(invalid)?;
            if defect.severity != FindingSeverity::HardFail
                || defect.unit.trim().is_empty()
                || defect.description.trim().is_empty()
            {
                return Err(invalid());
            }
        }
        let t = &self.thresholds;
        if t.max_protected_changed_pixels.value != 0.0 {
            return Err(invalid());
        }
        for (threshold, unit) in [
            (&t.max_protected_changed_pixels, "pixels"),
            (&t.max_novel_chroma_edge_ratio, "ratio"),
            (&t.max_color_bleed_outside_region_ratio, "ratio"),
            (&t.min_ink_contrast_visibility_ratio, "ratio"),
            (&t.max_screentone_energy_drift_ratio, "ratio"),
            (&t.max_palette_oklab_distance, "oklab_distance"),
        ] {
            if threshold.unit != unit
                || threshold.basis.trim().is_empty()
                || !(0.0..=1.0).contains(&threshold.value)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

fn defect_map<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<BTreeMap<String, DefectPolicy>, D::Error> {
    struct Visitor;
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = BTreeMap<String, DefectPolicy>;
        fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            fmt.write_str("one policy object per defect code")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut input: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = BTreeMap::new();
            while let Some((code, policy)) = input.next_entry()? {
                if values.insert(code, policy).is_some() {
                    return Err(A::Error::custom("duplicate defect code"));
                }
            }
            Ok(values)
        }
    }
    de.deserialize_map(Visitor)
}
