use crate::{
    ColorizerError, ColorizerResult, PageId, Project, ProjectStatus, ReferenceBankFile, RegionId,
    ReviewStatus, Sha256Digest,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionAnchor {
    pub target_region_id: RegionId,
    pub reference_id: String,
    pub reference_crop: [u32; 4],
    pub swatch_key: String,
    pub confidence: f32,
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorSwatch {
    pub key: String,
    pub srgb: [u8; 3],
    pub linear_rgb: [f32; 3],
    pub oklab: [f32; 3],
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    pub version: u64,
    pub status: ReviewStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterState {
    pub character_id: String,
    pub state_id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub distinguishing_features: Vec<String>,
    pub swatches: BTreeMap<String, ColorSwatch>,
    #[serde(default)]
    pub anchors: Vec<RegionAnchor>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorBible {
    #[serde(default = "crate::document::default_schema_version")]
    pub schema_version: u32,
    pub revision: u64,
    pub locked: bool,
    #[serde(default)]
    pub characters: Vec<CharacterState>,
    pub content_sha256: Sha256Digest,
}

pub fn lock_palette(
    project: &Project,
    proposed: &ColorBible,
    bank: &ReferenceBankFile,
) -> ColorizerResult<ColorBible> {
    crate::document::check_schema(bank.schema_version)?;
    crate::document::check_schema(proposed.schema_version)?;
    if proposed.revision != project.color_bible_rev.unwrap_or_default() {
        return Err(ColorizerError::StaleRevision {
            expected: project.color_bible_rev.unwrap_or_default(),
            actual: proposed.revision,
        });
    }
    let mut chars = BTreeSet::new();
    let references: BTreeMap<_, _> = bank
        .records
        .iter()
        .map(|r| (r.ref_id.as_str(), r))
        .collect();
    if references.len() != bank.records.len() {
        return Err(ColorizerError::DuplicateKey("reference bank".into()));
    }
    for state in &proposed.characters {
        crate::digest::validate_id(&state.character_id)?;
        crate::digest::validate_id(&state.state_id)?;
        if !chars.insert((&state.character_id, &state.state_id)) {
            return Err(ColorizerError::DuplicateKey("character state".into()));
        }
        if state.swatches.is_empty() {
            return Err(ColorizerError::Validation(
                "character state has no swatches".into(),
            ));
        }
        for (key, swatch) in &state.swatches {
            if key != &swatch.key
                || swatch.version == 0
                || swatch.status != ReviewStatus::Approved
                || swatch.evidence_ids.is_empty()
                || !swatch.linear_rgb.iter().all(|v| (0.0..=1.0).contains(v))
                || !swatch.oklab.iter().all(|v| v.is_finite())
            {
                return Err(ColorizerError::Validation(format!(
                    "unresolved or invalid swatch {key}"
                )));
            }
            let mut ids = BTreeSet::new();
            for id in &swatch.evidence_ids {
                let evidence = references
                    .get(id.as_str())
                    .ok_or_else(|| ColorizerError::MissingArtifact(id.clone()))?;
                if !ids.insert(id)
                    || evidence.status != ReviewStatus::Approved
                    || evidence
                        .character_id
                        .as_ref()
                        .is_some_and(|c| c != &state.character_id)
                    || evidence
                        .state_id
                        .as_ref()
                        .is_some_and(|s| s != &state.state_id)
                {
                    return Err(ColorizerError::Conflict(format!(
                        "duplicate, unresolved or mismatched evidence for {key}"
                    )));
                }
            }
        }
        for anchor in &state.anchors {
            let [x, y, w, h] = anchor.reference_crop;
            if !state.swatches.contains_key(&anchor.swatch_key)
                || !references.contains_key(anchor.reference_id.as_str())
                || !anchor.verified
                || !(0.0..=1.0).contains(&anchor.confidence)
                || w == 0
                || h == 0
                || x.checked_add(w).is_none()
                || y.checked_add(h).is_none()
            {
                return Err(ColorizerError::Validation(
                    "invalid or unresolved region anchor".into(),
                ));
            }
        }
    }
    let revision = proposed
        .revision
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("palette revisions".into()))?;
    let content_sha256 =
        Sha256Digest::from_bytes(&serde_json::to_vec(&(revision, &proposed.characters))?);
    Ok(ColorBible {
        schema_version: crate::SCHEMA_VERSION,
        revision,
        locked: true,
        characters: proposed.characters.clone(),
        content_sha256,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteDependency {
    pub page_id: PageId,
    pub region_id: RegionId,
    pub character_id: String,
    pub state_id: String,
}

pub fn revise_character_palette(
    project: &mut Project,
    current: &ColorBible,
    revised: &ColorBible,
    character_id: &str,
    state_id: &str,
    dependencies: &[PaletteDependency],
) -> ColorizerResult<BTreeMap<PageId, BTreeSet<RegionId>>> {
    crate::document::check_schema(current.schema_version)?;
    crate::document::check_schema(revised.schema_version)?;
    if !current.locked
        || !revised.locked
        || project.color_bible_rev != Some(current.revision)
        || current.revision.checked_add(1) != Some(revised.revision)
    {
        return Err(ColorizerError::Conflict(
            "expected one new locked palette revision".into(),
        ));
    }
    let selected = |c: &CharacterState| c.character_id == character_id && c.state_id == state_id;
    let before = current.characters.iter().find(|c| selected(c));
    let after = revised.characters.iter().find(|c| selected(c));
    if before.is_none()
        || after.is_none()
        || before == after
        || !current
            .characters
            .iter()
            .filter(|c| !selected(c))
            .eq(revised.characters.iter().filter(|c| !selected(c)))
    {
        return Err(ColorizerError::Conflict(
            "revision must change exactly the named character state".into(),
        ));
    }
    let known: BTreeSet<_> = project.pages.iter().map(|p| &p.page_id).collect();
    let mut affected = BTreeMap::<_, BTreeSet<_>>::new();
    for dep in dependencies
        .iter()
        .filter(|d| d.character_id == character_id && d.state_id == state_id)
    {
        if !known.contains(&dep.page_id) {
            return Err(ColorizerError::Validation(
                "unknown palette dependency page".into(),
            ));
        }
        affected
            .entry(dep.page_id.clone())
            .or_default()
            .insert(dep.region_id.clone());
    }
    for page in &mut project.pages {
        if affected.contains_key(&page.page_id) {
            page.invalidate_color();
        }
    }
    project.color_bible_rev = Some(revised.revision);
    if !affected.is_empty() && project.status == ProjectStatus::Completed {
        project.status = ProjectStatus::ReviewRequired;
    }
    Ok(affected)
}
