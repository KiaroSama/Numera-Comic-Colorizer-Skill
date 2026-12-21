use super::*;

pub(super) fn scope_palette(
    mut palette: ColorBible,
    regions: &RegionEvidence,
) -> ColorizerResult<(ColorBible, Sha256Digest)> {
    let keys: std::collections::BTreeSet<_> = regions
        .regions
        .iter()
        .filter_map(|region| {
            region
                .character_id
                .as_deref()
                .map(|character| (character, region.state_id.as_deref().unwrap_or_default()))
        })
        .collect();
    let mut selected = Vec::with_capacity(keys.len());
    for (character, state) in keys {
        let mut matches = palette
            .characters
            .iter()
            .filter(|entry| entry.character_id == character && entry.state_id == state);
        selected.push(
            matches
                .next()
                .ok_or_else(|| invalid("referenced palette state is missing"))?
                .clone(),
        );
        if matches.next().is_some() {
            return Err(ColorizerError::DuplicateKey(format!(
                "palette state {character}/{state}"
            )));
        }
    }
    palette.characters = selected;
    let digest =
        Sha256Digest::from_bytes(&serde_json::to_vec(&(palette.locked, &palette.characters))?);
    Ok((palette, digest))
}
