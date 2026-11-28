use crate::{ColorizerError, ColorizerResult, PageId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneLightingOverride {
    pub scene_id: String,
    #[serde(default)]
    pub page_ids: Vec<PageId>,
    pub temperature_bias: f32,
    pub saturation_multiplier: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint_srgb: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneContext {
    pub revision: u64,
    #[serde(default)]
    pub overrides: Vec<SceneLightingOverride>,
}
impl SceneContext {
    pub fn lighting_for(&self, page: &PageId) -> ColorizerResult<Option<&SceneLightingOverride>> {
        let mut assigned = BTreeSet::new();
        let mut result = None;
        for row in &self.overrides {
            if row.scene_id.trim().is_empty()
                || !(-1.0..=1.0).contains(&row.temperature_bias)
                || !(0.0..=2.0).contains(&row.saturation_multiplier)
                || row.page_ids.is_empty()
            {
                return Err(ColorizerError::Validation(
                    "invalid scene lighting override".into(),
                ));
            }
            for id in &row.page_ids {
                if !assigned.insert(id) {
                    return Err(ColorizerError::DuplicateKey(format!(
                        "scene lighting for {id}"
                    )));
                }
                if page == id {
                    result = Some(row);
                }
            }
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBrief {
    pub character_id: String,
    pub state_id: String,
    pub round: u8,
}

pub fn build_search_briefs(
    unresolved: &[(String, String)],
    rounds: &BTreeMap<(String, String), u8>,
) -> Vec<SearchBrief> {
    let mut selected = BTreeSet::new();
    unresolved
        .iter()
        .filter_map(|key| {
            let used = rounds.get(key).copied().unwrap_or_default();
            if !selected.insert(key) || used >= 3 {
                return None;
            }
            Some(SearchBrief {
                character_id: key.0.clone(),
                state_id: key.1.clone(),
                round: used + 1,
            })
        })
        .collect()
}
