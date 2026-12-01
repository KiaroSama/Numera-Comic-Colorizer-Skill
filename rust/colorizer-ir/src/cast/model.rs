//! Cast input documents and review packet types.

use super::MAX_APPEARANCES;
use crate::{ColorizerError, ColorizerResult, RelativeWorkPath, Sha256Digest, document};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ViewName {
    FaceFront,
    FaceThreeQuarter,
    FaceProfile,
    BodyFront,
    BodySide,
    BodyBack,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub view: ViewName,
    pub rect: [u32; 4],
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RightsBasis {
    UserAuthorized,
    OriginalCreation,
    Licensed,
    PublicDomain,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: RelativeWorkPath,
    pub sha256: Sha256Digest,
    pub locator: String,
    pub rights_basis: RightsBasis,
    pub rights: String,
    #[serde(default)]
    pub views: Vec<View>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub path: RelativeWorkPath,
    pub sha256: Sha256Digest,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub character_id: String,
    pub state_id: String,
}

impl Appearance {
    pub(super) fn validate(&self) -> ColorizerResult<()> {
        crate::digest::validate_id(&self.character_id)?;
        crate::digest::validate_id(&self.state_id)
    }

    pub(super) fn new(character_id: &str, state_id: &str) -> Self {
        Self {
            character_id: character_id.to_owned(),
            state_id: state_id.to_owned(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    pub schema_version: u32,
    pub appearances: Vec<Appearance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub non_cast_props: Vec<Appearance>,
}

impl Roster {
    pub(super) fn normalize(&mut self) -> ColorizerResult<()> {
        document::check_schema(self.schema_version)?;
        if self
            .appearances
            .len()
            .saturating_add(self.non_cast_props.len())
            > MAX_APPEARANCES
        {
            return Err(ColorizerError::BudgetExhausted("cast appearances".into()));
        }
        for rows in [&mut self.appearances, &mut self.non_cast_props] {
            for entry in rows.iter() {
                entry.validate()?;
            }
            rows.sort_unstable();
            if rows.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(ColorizerError::DuplicateKey(
                    "cast appearance or prop".into(),
                ));
            }
        }
        let characters: BTreeSet<_> = self
            .appearances
            .iter()
            .map(|row| &row.character_id)
            .collect();
        if self
            .non_cast_props
            .iter()
            .any(|prop| characters.contains(&prop.character_id))
        {
            return Err(ColorizerError::Conflict(
                "a cast identity cannot also be declared as a prop".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanInput {
    pub schema_version: u32,
    pub character_id: String,
    pub state_id: String,
    pub sources: Vec<Source>,
}

#[derive(Debug, Serialize)]
pub struct PlannedView {
    pub view: ViewName,
    pub source_index: Option<usize>,
    pub rect: Option<[u32; 4]>,
}

#[derive(Debug, Serialize)]
pub struct ReferencePlan {
    pub schema_version: u32,
    pub character_id: String,
    pub state_id: String,
    pub mode: &'static str,
    pub views: Vec<PlannedView>,
    pub missing_views: Vec<ViewName>,
    pub sources: Vec<Source>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub schema_version: u32,
    pub character_id: String,
    pub state_id: String,
    pub revision: u64,
    pub era: String,
    pub identity: String,
    pub image: Image,
    pub views: Vec<View>,
    pub sources: Vec<Source>,
    pub reconstructed_views: Vec<ViewName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub achromatic_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegisteredSheet {
    pub sheet: Sheet,
    pub width: u32,
    pub height: u32,
    pub sheet_sha256: Sha256Digest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Accept,
    Reject,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HumanReceipt {
    pub schema_version: u32,
    pub packet_sha256: Sha256Digest,
    pub human_id: String,
    pub decision: Decision,
    pub evidence: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedDecision {
    pub receipt: HumanReceipt,
    pub recorded_utc: String,
}

#[derive(Debug, Serialize)]
pub struct ApprovalPacket {
    #[serde(flatten)]
    pub(super) body: PacketBody,
    pub packet_sha256: Sha256Digest,
}

#[derive(Debug, Serialize)]
pub(super) struct PacketBody {
    pub(super) schema_version: u32,
    pub(super) project_id: String,
    pub(super) source_sha256: Sha256Digest,
    pub(super) scope_revision: u64,
    pub(super) review_round: u64,
    pub(super) appearances: Vec<Appearance>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) non_cast_props: Vec<Appearance>,
    pub(super) sheets: Vec<RegisteredSheet>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub status: &'static str,
    pub missing_appearances: Vec<Appearance>,
    pub packet_sha256: Option<Sha256Digest>,
}

/// Exact encoded bytes and decoded geometry confirmed by the image reader.
pub struct Raster {
    pub bytes: Vec<u8>,
    pub dimensions: [u32; 2],
    pub extension: &'static str,
}
