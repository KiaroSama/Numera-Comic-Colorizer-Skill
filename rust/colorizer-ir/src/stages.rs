use crate::{ColorizerError, ColorizerResult, PageId, Sha256Digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageRole {
    Stage1ReferencePlanner,
    Stage2ProtectionLayoutPlanner,
    Stage3ReferencePaletteReview,
    Stage4ColorApplication,
    Stage5aAdversarialReviewer,
    Stage5bDefectRepair,
    Stage6FinalDelivery,
}
impl StageRole {
    pub fn stage(self) -> u8 {
        match self {
            Self::Stage1ReferencePlanner => 1,
            Self::Stage2ProtectionLayoutPlanner => 2,
            Self::Stage3ReferencePaletteReview => 3,
            Self::Stage4ColorApplication => 4,
            Self::Stage5aAdversarialReviewer | Self::Stage5bDefectRepair => 5,
            Self::Stage6FinalDelivery => 6,
        }
    }
}

pub type DependencyHashes = BTreeMap<String, Sha256Digest>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StageReceipt {
    pub role: StageRole,
    #[serde(default)]
    pub page_id: Option<PageId>,
    pub revision: u64,
    pub dependencies: DependencyHashes,
    pub output_sha256: Sha256Digest,
}
impl StageReceipt {
    pub fn verify(
        &self,
        revision: u64,
        current: &DependencyHashes,
        output: &Sha256Digest,
    ) -> ColorizerResult<()> {
        if self.revision != revision {
            return Err(ColorizerError::StaleRevision {
                expected: revision,
                actual: self.revision,
            });
        }
        if self.dependencies.is_empty()
            || &self.dependencies != current
            || &self.output_sha256 != output
        {
            return Err(ColorizerError::DigestMismatch(
                "stage dependency or output".into(),
            ));
        }
        Ok(())
    }
}
