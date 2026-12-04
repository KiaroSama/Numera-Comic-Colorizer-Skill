//! Select one reviewed appearance and carry other draft work across its publication.
use crate::{character_import::PROPOSAL, files::*};
use colorizer_ir::*;
use std::collections::{BTreeMap, BTreeSet};

fn identity(state: &CharacterState) -> (&str, &str) {
    (&state.character_id, &state.state_id)
}

fn digest(bible: &ColorBible) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&(
        bible.revision,
        &bible.characters,
    ))?))
}

pub(crate) fn select(
    root: &WorkRoot,
    current: &ColorBible,
    character: &str,
    state: &str,
) -> ColorizerResult<(ColorBible, ColorBible)> {
    let draft: ColorBible = read(&path(root, PROPOSAL)?)?;
    if draft.revision != current.revision {
        return Err(ColorizerError::StaleRevision {
            expected: current.revision,
            actual: draft.revision,
        });
    }
    if draft.schema_version != SCHEMA_VERSION
        || draft.locked
        || digest(&draft)? != draft.content_sha256
    {
        return Err(invalid(
            "invalid staged palette; prepare a current proposal",
        ));
    }
    let mut seen = BTreeSet::new();
    if draft.characters.iter().any(|s| !seen.insert(identity(s))) {
        return Err(ColorizerError::DuplicateKey(
            "staged character state".into(),
        ));
    }
    let named = (character, state);
    let selected = draft
        .characters
        .iter()
        .find(|s| identity(s) == named)
        .ok_or_else(|| invalid("named character state is missing from the staged palette"))?;
    let mut proposal = current.clone();
    if let Some(old) = proposal
        .characters
        .iter_mut()
        .find(|s| identity(s) == named)
    {
        old.clone_from(selected);
    } else {
        proposal.characters.push(selected.clone());
    }
    Ok((proposal, draft))
}

pub(crate) fn remaining(
    published: &ColorBible,
    draft: ColorBible,
    named: (&str, &str),
) -> ColorizerResult<Vec<u8>> {
    let mut next = published.clone();
    next.locked = false;
    let positions: BTreeMap<_, _> = published
        .characters
        .iter()
        .enumerate()
        .map(|(i, s)| (identity(s), i))
        .collect();
    for state in draft.characters {
        let key = identity(&state);
        if key == named {
            continue;
        }
        if let Some(&index) = positions.get(&key) {
            next.characters[index] = state;
        } else {
            next.characters.push(state);
        }
    }
    next.content_sha256 = digest(&next)?;
    bounded_json_bytes(&next)
}
