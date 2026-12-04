//! Agent-selected patches stay separate from the published reference bank until palette review.
use crate::files::{invalid, optional, path};
use colorizer_ir::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PENDING: &str = "references/correspondence-materials.json";
pub(crate) const BANK: &str = "references/bank.json";

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct PendingMaterials {
    #[serde(flatten)]
    pub(crate) bank: ReferenceBankFile,
    // A hand-edited draft can reference our patches without retaining our measured swatch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) profiles: BTreeMap<String, Sha256Digest>,
}

pub(crate) fn profile_key(character: &str, state: &str, part: &str) -> String {
    // Each validated identity excludes the separator.
    format!("{character}:{state}:{part}")
}

pub(crate) fn profile_digest(swatch: &ColorSwatch) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(swatch)?))
}

pub(crate) fn load(root: &WorkRoot) -> ColorizerResult<PendingMaterials> {
    let pending: PendingMaterials = optional(&path(root, PENDING)?)?.unwrap_or_default();
    if pending.bank.schema_version != SCHEMA_VERSION
        || pending.bank.records.iter().any(|r| {
            r.source_type != ReferenceSourceType::Provisional
                || r.status != ReviewStatus::Provisional
                || r.priority != ReferenceSourceType::Provisional.priority()
        })
    {
        return Err(invalid("invalid pending correspondence material bank"));
    }
    Ok(pending)
}

/// Apply the selected promotions in memory. The caller either discards the dry run or writes both
/// banks inside the same transaction as the locked palette and its validated assignments.
pub(crate) fn promote_used(
    root: &WorkRoot,
    proposal: &ColorBible,
    pending: &mut PendingMaterials,
    bank: &mut ReferenceBankFile,
    appearance: Option<(&str, &str)>,
) -> ColorizerResult<bool> {
    let eligible = |s: &&CharacterState| {
        appearance.is_none_or(|(c, a)| s.character_id == c && s.state_id == a)
    };
    let used: BTreeSet<_> = proposal
        .characters
        .iter()
        .filter(eligible)
        .flat_map(|s| s.swatches.values())
        .flat_map(|s| s.materials.iter().map(|m| m.ref_id.as_str()))
        .collect();
    let mut selected = Vec::new();
    pending.bank.records.retain(|r| {
        if !used.contains(r.ref_id.as_str()) {
            return true;
        }
        let mut approved = r.clone();
        approved.status = ReviewStatus::Approved;
        approved.source_type = ReferenceSourceType::UserLocked;
        approved.priority = approved.source_type.priority();
        selected.push(approved);
        false
    });
    if selected.is_empty() {
        return Ok(false);
    }
    let promoted: BTreeSet<_> = selected.iter().map(|r| r.ref_id.as_str()).collect();
    for state in proposal.characters.iter().filter(eligible) {
        for (key, swatch) in &state.swatches {
            if swatch
                .materials
                .iter()
                .any(|m| promoted.contains(m.ref_id.as_str()))
            {
                pending
                    .profiles
                    .remove(&profile_key(&state.character_id, &state.state_id, key));
            }
        }
    }
    ingest_references(
        root,
        bank,
        &ReferenceSubmission {
            schema_version: SCHEMA_VERSION,
            records: selected,
        },
    )?;
    Ok(true)
}
