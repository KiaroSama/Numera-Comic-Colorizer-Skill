use crate::{
    ColorizerError, ColorizerResult, PageId, Project, ProjectStatus, ReferenceBankFile, RegionId,
    ReviewStatus, Sha256Digest,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<crate::AnchorScope>,
    pub target_region_id: RegionId,
    pub reference_id: String,
    pub reference_crop: [u32; 4],
    pub swatch_key: String,
    pub confidence: f32,
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorSwatch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<crate::MaterialSample>,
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

impl ColorBible {
    pub fn validate_locked_revision(&self, expected: Option<u64>) -> ColorizerResult<()> {
        crate::document::check_schema(self.schema_version)?;
        if !self.locked || self.revision == 0 || Some(self.revision) != expected {
            return Err(ColorizerError::Validation(
                "expected the requested locked palette revision".into(),
            ));
        }
        let digest =
            Sha256Digest::from_bytes(&serde_json::to_vec(&(self.revision, &self.characters))?);
        if self.content_sha256 != digest {
            return Err(ColorizerError::DigestMismatch("color bible".into()));
        }
        Ok(())
    }
}

pub fn lock_palette(
    project: &Project,
    proposed: &ColorBible,
    bank: &ReferenceBankFile,
) -> ColorizerResult<ColorBible> {
    if proposed.revision != project.color_bible_rev.unwrap_or_default() {
        return Err(ColorizerError::StaleRevision {
            expected: project.color_bible_rev.unwrap_or_default(),
            actual: proposed.revision,
        });
    }
    for key in proposed
        .characters
        .iter()
        .flat_map(|state| state.swatches.keys())
    {
        crate::digest::validate_id(key)?;
    }
    validate_palette_evidence(project, proposed, bank)?;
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

/// Verify the reviewed colors and region bindings before publishing a proposal or stored revision.
pub fn validate_palette_evidence(
    project: &Project,
    proposed: &ColorBible,
    bank: &ReferenceBankFile,
) -> ColorizerResult<()> {
    crate::document::check_schema(bank.schema_version)?;
    crate::document::check_schema(proposed.schema_version)?;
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
                    || !evidence.approves_binding(&state.character_id, &state.state_id, key)
                {
                    return Err(ColorizerError::Conflict(format!(
                        "duplicate, unresolved or mismatched evidence for {key}"
                    )));
                }
            }
            if !swatch.materials.is_empty() {
                let mut materials = BTreeSet::new();
                for sample in &swatch.materials {
                    let record = references
                        .get(sample.ref_id.as_str())
                        .ok_or_else(|| ColorizerError::MissingArtifact(sample.ref_id.clone()))?;
                    let [_, _, w, h] = sample.source_crop;
                    let ref_id = crate::material_reference_id(
                        &state.character_id,
                        &state.state_id,
                        key,
                        &sample.source_sha256,
                        sample.source_crop,
                    )?;
                    if sample.ref_id != ref_id
                        || record.priority != 0
                        || record.local_relpath.as_str()
                            != format!("references/material-{}.png", sample.patch_sha256)
                        || !ids.contains(&sample.ref_id)
                        || !materials.insert(&sample.ref_id)
                        || record.sha256 != sample.patch_sha256
                        || record.crop_rect != Some(sample.source_crop)
                        || record.part.as_deref() != Some(key)
                        || record.source_type != crate::ReferenceSourceType::UserLocked
                        || sample.sample_count == 0
                        || sample.sample_count > u64::from(w) * u64::from(h)
                    {
                        return Err(ColorizerError::Conflict(format!(
                            "invalid material evidence for {key}"
                        )));
                    }
                }
                if materials != ids {
                    return Err(ColorizerError::Conflict(format!(
                        "incomplete material evidence for {key}"
                    )));
                }
            }
        }
        for anchor in &state.anchors {
            let [x, y, w, h] = anchor.reference_crop;
            if anchor.scope.is_none()
                && state
                    .swatches
                    .get(&anchor.swatch_key)
                    .is_some_and(|s| !s.materials.is_empty())
            {
                return Err(ColorizerError::Conflict(
                    "material anchor requires a page and mask identity".into(),
                ));
            }
            if let Some(scope) = &anchor.scope {
                let valid_page = project.pages.iter().any(|p| {
                    p.page_id == scope.page_id
                        && p.canonical_sha256 == scope.source_sha256
                        && p.mask_rev == Some(scope.mask_rev)
                });
                if scope.target.label.to_string() != anchor.target_region_id.as_str()
                    || !valid_page
                    || !state.swatches.get(&anchor.swatch_key).is_some_and(|s| {
                        s.materials.iter().any(|m| {
                            m.ref_id == anchor.reference_id
                                && m.source_crop == anchor.reference_crop
                        })
                    })
                {
                    return Err(ColorizerError::Conflict(
                        "stale or mismatched character anchor".into(),
                    ));
                }
            }
            if !state.swatches.contains_key(&anchor.swatch_key)
                || !references
                    .get(anchor.reference_id.as_str())
                    .is_some_and(|r| {
                        r.approves_binding(&state.character_id, &state.state_id, &anchor.swatch_key)
                    })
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
    Ok(())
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
    let selected = |c: &CharacterState| c.character_id == character_id && c.state_id == state_id;
    let before = current.characters.iter().find(|c| selected(c));
    let after = revised.characters.iter().find(|c| selected(c));
    if after.is_none()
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
    update_pages(project, current, revised, dependencies, |c, s| {
        c == character_id && s == state_id
    })
}

/// Reconfirm several page assignments together after the user changes their masks.
pub fn rebind_material_anchors(
    project: &mut Project,
    current: &ColorBible,
    revised: &ColorBible,
    dependencies: &[PaletteDependency],
) -> ColorizerResult<BTreeMap<PageId, BTreeSet<RegionId>>> {
    let mut changed = BTreeSet::new();
    if current.characters.len() != revised.characters.len() {
        return Err(ColorizerError::Conflict(
            "rebind requires the same character states".into(),
        ));
    }
    for (old, new) in current.characters.iter().zip(&revised.characters) {
        if old == new {
            continue;
        }
        let mut unchanged = new.clone();
        unchanged.anchors.clone_from(&old.anchors);
        if &unchanged != old
            || !old
                .anchors
                .iter()
                .filter(|a| a.scope.is_none())
                .eq(new.anchors.iter().filter(|a| a.scope.is_none()))
        {
            return Err(ColorizerError::Conflict(
                "rebind can change only material region anchors".into(),
            ));
        }
        changed.insert((new.character_id.as_str(), new.state_id.as_str()));
    }
    if changed.is_empty() {
        return Err(ColorizerError::Conflict(
            "material assignments already current".into(),
        ));
    }
    update_pages(project, current, revised, dependencies, |c, s| {
        changed.contains(&(c, s))
    })
}

fn update_pages(
    project: &mut Project,
    current: &ColorBible,
    revised: &ColorBible,
    dependencies: &[PaletteDependency],
    selected: impl Fn(&str, &str) -> bool,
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
    let known: BTreeSet<_> = project.pages.iter().map(|p| &p.page_id).collect();
    let mut affected = BTreeMap::<_, BTreeSet<_>>::new();
    for dep in dependencies
        .iter()
        .filter(|d| selected(&d.character_id, &d.state_id))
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
    for anchor in current
        .characters
        .iter()
        .chain(&revised.characters)
        .filter(|s| selected(&s.character_id, &s.state_id))
        .flat_map(|state| &state.anchors)
    {
        if let Some(scope) = &anchor.scope {
            affected
                .entry(scope.page_id.clone())
                .or_default()
                .insert(anchor.target_region_id.clone());
        }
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
