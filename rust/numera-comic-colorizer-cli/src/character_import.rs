//! Build a palette proposal from user-labelled material patches.
use crate::{files::*, material_bindings::ScopedPage, pending_materials};
use colorizer_ir::*;
use image::ImageFormat;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    path::Path,
};

pub(crate) const PROPOSAL: &str = "references/palette-proposal.json";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub(crate) schema_version: u32,
    pub(crate) parts: Vec<Part>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Part {
    pub(crate) character_id: String,
    pub(crate) state_id: String,
    pub(crate) part: String,
    pub(crate) images: Vec<Source>,
    pub(crate) targets: Vec<Target>,
    #[serde(default)]
    pub(crate) replace_existing: bool,
    #[serde(default)]
    pub(crate) replace_targets: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub(crate) path: RelativeWorkPath,
    pub(crate) sha256: Option<Sha256Digest>,
    pub(crate) crop: Option<[u32; 4]>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) page_id: PageId,
    pub(crate) label: u16,
    #[serde(skip)]
    pub(crate) sample_id: Option<String>,
    #[serde(skip)]
    pub(crate) confidence: Option<f32>,
}

#[derive(Default)]
struct Patches {
    bytes: BTreeMap<String, Vec<u8>>,
    total_bytes: usize,
    records: Vec<ReferenceRecord>,
}

impl Patches {
    fn sample(
        &mut self,
        dir: &Path,
        part: &Part,
        source: &Source,
        source_type: ReferenceSourceType,
    ) -> ColorizerResult<MaterialSample> {
        let file = source
            .path
            .as_str()
            .split('/')
            .fold(dir.to_path_buf(), |current, part| current.join(part));
        if file.canonicalize()? != file || !file.is_file() {
            return Err(ColorizerError::InvalidPath(source.path.to_string()));
        }
        let (img, source_sha256) = colorizer_io::read_character_image(&file)?;
        if source
            .sha256
            .as_ref()
            .is_some_and(|expected| expected != &source_sha256)
        {
            return Err(ColorizerError::DigestMismatch(source.path.to_string()));
        }
        let crop = source.crop.unwrap_or([0, 0, img.width(), img.height()]);
        let [x, y, w, h] = crop;
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|n| n > img.width())
            || y.checked_add(h).is_none_or(|n| n > img.height())
            || u64::from(w) * u64::from(h) > 2 * 1024 * 1024
        {
            return Err(invalid(
                "reference crop exceeds image or 2 megapixel patch limit",
            ));
        }
        let patch = img.crop_imm(x, y, w, h);
        let (color, [luma_range, chroma_range, mean_luma_step]) =
            colorizer_vision::measure_material(&patch)?;
        let mut out = Cursor::new(Vec::new());
        patch
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| invalid(e.to_string()))?;
        let bytes = out.into_inner();
        let hash = Sha256Digest::from_bytes(&bytes);
        let name = format!("references/material-{hash}.png");
        if !self.bytes.contains_key(&name) {
            self.total_bytes += bytes.len();
            if self.total_bytes > 64 << 20 {
                return Err(ColorizerError::BudgetExhausted("staged patch bytes".into()));
            }
            self.bytes.insert(name.clone(), bytes);
        }
        let ref_id = material_reference_id(
            &part.character_id,
            &part.state_id,
            &part.part,
            &source_sha256,
            crop,
        )?;
        self.records.push(ReferenceRecord {
            ref_id: ref_id.clone(),
            local_relpath: RelativeWorkPath::new(name)?,
            sha256: hash.clone(),
            source_type,
            priority: source_type.priority(),
            source_page_url: None,
            image_url_sanitized: None,
            retrieved_utc: utc()?,
            attribution: None,
            crop_rect: Some(crop),
            series_edition: None,
            character_id: Some(part.character_id.clone()),
            state_id: Some(part.state_id.clone()),
            part: Some(part.part.clone()),
            lighting_note: None,
            status: if source_type == ReferenceSourceType::Provisional {
                ReviewStatus::Provisional
            } else {
                ReviewStatus::Approved
            },
        });
        Ok(MaterialSample {
            ref_id,
            source_sha256,
            patch_sha256: hash,
            source_crop: crop,
            srgb: color.srgb,
            sample_count: color.sample_count,
            luma_range,
            chroma_range,
            mean_luma_step,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileUpdate {
    Manual,
    Attach,
    ExtendProvisional,
}

fn propose_swatch(
    part: &Part,
    mut materials: Vec<MaterialSample>,
    previous: Option<&ColorSwatch>,
    update: ProfileUpdate,
) -> ColorizerResult<ColorSwatch> {
    if update != ProfileUpdate::Manual
        && let Some(old) = previous
    {
        if materials.iter().all(|m| old.materials.contains(m)) {
            return Ok(old.clone());
        }
        if update != ProfileUpdate::ExtendProvisional {
            return Err(ColorizerError::Conflict(format!(
                "cannot add evidence to locked or manually supplied swatch {}",
                part.part
            )));
        }
        for old_sample in &old.materials {
            match materials.iter().find(|m| m.ref_id == old_sample.ref_id) {
                Some(current) if current != old_sample => {
                    return Err(invalid("material identity has inconsistent measurements"));
                }
                Some(_) => (),
                None => materials.push(old_sample.clone()),
            }
        }
    }
    materials.sort_by(|a, b| a.ref_id.cmp(&b.ref_id));
    // Correspondence can reuse identical pixels at distinct source crops.
    // Keep every source-bound sample and target anchor, but weigh the pixels once.
    let mut unique_colors = BTreeMap::new();
    for sample in &materials {
        if let Some(previous) = unique_colors.insert(&sample.patch_sha256, sample.srgb) {
            if update == ProfileUpdate::Manual {
                return Err(invalid("duplicate patch for one character part"));
            }
            if previous != sample.srgb {
                return Err(invalid("identical patches have inconsistent colors"));
            }
        }
    }
    let colors: Vec<_> = if update == ProfileUpdate::Manual {
        materials
            .iter()
            .map(|sample| sample.srgb.map(colorcore_rs::srgb_u8_to_linear))
            .collect()
    } else {
        // The digest order makes accumulation independent of new reference IDs.
        unique_colors
            .into_values()
            .map(|srgb| srgb.map(colorcore_rs::srgb_u8_to_linear))
            .collect()
    };
    let labs: Vec<_> = colors
        .iter()
        .copied()
        .map(colorcore_rs::linear_srgb_to_oklab)
        .collect();
    for (i, lab) in labs.iter().enumerate() {
        if labs[..i].iter().any(|other| {
            lab.iter()
                .zip(other)
                .map(|(v, u)| (v - u).powi(2))
                .sum::<f32>()
                > 0.12_f32.powi(2)
        }) {
            return Err(ColorizerError::Conflict(format!(
                "incompatible colors for {} / {} / {}; split states or narrow the crops",
                part.character_id, part.state_id, part.part
            )));
        }
    }
    let linear_rgb: [f32; 3] =
        std::array::from_fn(|i| colors.iter().map(|v| v[i]).sum::<f32>() / colors.len() as f32);
    if let Some(old) = previous {
        if old.materials == materials {
            return Ok(old.clone());
        }
        if old.materials.is_empty()
            || (!part.replace_existing && update != ProfileUpdate::ExtendProvisional)
        {
            return Err(ColorizerError::Conflict(format!(
                "existing swatch {}; replacing an imported profile requires replace_existing",
                part.part
            )));
        }
    }
    Ok(ColorSwatch {
        key: part.part.clone(),
        srgb: linear_rgb.map(colorcore_rs::linear_to_srgb_u8),
        linear_rgb,
        oklab: colorcore_rs::linear_srgb_to_oklab(linear_rgb),
        evidence_ids: materials.iter().map(|m| m.ref_id.clone()).collect(),
        materials,
        version: previous
            .map_or(0, |s| s.version)
            .checked_add(1)
            .ok_or_else(|| invalid("swatch versions exhausted"))?,
        status: ReviewStatus::Provisional,
    })
}

fn add_part(
    root: &WorkRoot,
    project: &Project,
    part: &Part,
    swatch: ColorSwatch,
    state: &mut CharacterState,
    pages: &mut BTreeMap<PageId, ScopedPage>,
) -> ColorizerResult<()> {
    let sample = &swatch.materials[0];
    let mut seen = BTreeSet::new();
    let manual = part.targets.iter().all(|t| t.sample_id.is_none());
    // Refresh the evidence on existing assignments when replacing a profile.
    for anchor in state
        .anchors
        .iter_mut()
        .filter(|a| a.scope.is_some() && a.swatch_key == part.part)
    {
        if anchor.reference_id != sample.ref_id
            && (manual
                || !swatch
                    .materials
                    .iter()
                    .any(|m| m.ref_id == anchor.reference_id))
        {
            anchor.reference_id.clone_from(&sample.ref_id);
            anchor.reference_crop = sample.source_crop;
            anchor.verified = false;
        }
    }
    for target in &part.targets {
        if target.label == 0 || !seen.insert((&target.page_id, target.label)) {
            return Err(invalid("duplicate or zero region label"));
        }
        let page = project
            .pages
            .iter()
            .find(|p| {
                p.page_id == target.page_id && p.classification != PageClassification::Colored
            })
            .ok_or_else(|| invalid("target requires an editable project page"))?;
        let loaded = match pages.entry(page.page_id.clone()) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(ScopedPage::load(root, page)?)
            }
        };
        let scope = loaded.scope(target.label)?;
        let sample = match &target.sample_id {
            None => sample,
            Some(id) => swatch
                .materials
                .iter()
                .find(|m| &m.ref_id == id)
                .ok_or_else(|| invalid("unknown anchor reference crop"))?,
        };
        let region = RegionId::new(target.label.to_string())?;
        if let Some(a) = state.anchors.iter_mut().find(|a| {
            a.target_region_id == region
                && a.scope
                    .as_ref()
                    .is_some_and(|s| s.page_id == target.page_id)
        }) {
            if a.swatch_key != part.part {
                return Err(ColorizerError::Conflict(
                    "region already assigned to another part".into(),
                ));
            }
            if target.sample_id.is_some() && a.reference_id != sample.ref_id {
                a.reference_id.clone_from(&sample.ref_id);
                a.reference_crop = sample.source_crop;
                a.verified = false;
            }
            if a.scope.as_ref() != Some(&scope) {
                a.scope = Some(scope);
                a.verified = false;
            }
            if !a.verified
                && let Some(confidence) = target.confidence
            {
                a.confidence = confidence;
            }
        } else {
            state.anchors.push(RegionAnchor {
                target_region_id: region,
                reference_id: sample.ref_id.clone(),
                reference_crop: sample.source_crop,
                swatch_key: part.part.clone(),
                verified: false,
                confidence: target.confidence.unwrap_or(if target.sample_id.is_some() {
                    0.0
                } else {
                    1.0
                }),
                scope: Some(scope),
            });
        }
    }
    state.anchors.sort_by(|a, b| {
        (a.scope.as_ref().map(|s| &s.page_id), &a.target_region_id)
            .cmp(&(b.scope.as_ref().map(|s| &s.page_id), &b.target_region_id))
    });
    state.swatches.insert(part.part.clone(), swatch);
    Ok(())
}

fn check_locked_part(
    locked: &ColorBible,
    part: &Part,
    swatch: &ColorSwatch,
) -> ColorizerResult<()> {
    for state in &locked.characters {
        let owner = state.character_id == part.character_id && state.state_id == part.state_id;
        if owner
            && state
                .swatches
                .get(&part.part)
                .is_some_and(|old| old.materials != swatch.materials || old.srgb != swatch.srgb)
        {
            return Err(ColorizerError::Conflict(
                "a correspondence proposal cannot replace a locked swatch".into(),
            ));
        }
        for anchor in &state.anchors {
            if let Some(scope) = &anchor.scope
                && (!owner || anchor.swatch_key != part.part)
                && part.targets.iter().any(|target| {
                    target.page_id == scope.page_id && target.label == scope.target.label
                })
            {
                return Err(ColorizerError::Conflict(
                    "target already has a locked material assignment".into(),
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn import(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    bank: &mut ReferenceBankFile,
    manifest: &Path,
) -> ColorizerResult<Value> {
    let manifest_path = manifest.canonicalize()?;
    let dir = manifest_path
        .parent()
        .ok_or_else(|| invalid("missing manifest directory"))?;
    stage(root, lock, project, bank, dir, read(&manifest_path)?, None)
}

pub(crate) fn stage(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    bank: &mut ReferenceBankFile,
    dir: &Path,
    mut manifest: Manifest,
    report: Option<(&RelativeWorkPath, &CorrespondenceResult)>,
) -> ColorizerResult<Value> {
    if manifest.schema_version != SCHEMA_VERSION
        || manifest.parts.is_empty()
        || manifest.parts.len() > 64
        || manifest
            .parts
            .iter()
            .any(|p| p.images.is_empty() || (p.targets.is_empty() && !p.replace_targets))
        || manifest.parts.iter().map(|p| p.images.len()).sum::<usize>() > 64
        || manifest
            .parts
            .iter()
            .map(|p| p.targets.len())
            .sum::<usize>()
            > 256
    {
        return Err(invalid(
            "expected schema v1, 1..64 patches and up to 256 targets; only replacements may clear targets",
        ));
    }
    let cast = cast::approved_cast(root, project)?;
    let base = project.color_bible_rev.unwrap_or_default();
    let locked_palette: Option<ColorBible> = if report.is_some() && base != 0 {
        Some(read(&path(root, crate::cmd_palette::PALETTE)?)?)
    } else {
        None
    };
    let mut proposal: ColorBible =
        match optional::<ColorBible>(&path(root, PROPOSAL)?)?.filter(|p| p.revision == base) {
            Some(p) => p,
            None if base != 0 => read(&path(root, crate::cmd_palette::PALETTE)?)?,
            None => ColorBible {
                schema_version: SCHEMA_VERSION,
                revision: 0,
                locked: false,
                characters: vec![],
                content_sha256: Sha256Digest::from_bytes(b"[]"),
            },
        };
    proposal.locked = false;
    let mut pending = pending_materials::load(root)?;
    let published_ids: BTreeSet<_> = bank.records.iter().map(|r| r.ref_id.clone()).collect();
    let pending_ids: BTreeSet<_> = pending
        .bank
        .records
        .iter()
        .map(|r| r.ref_id.as_str())
        .collect();
    let source_type = if report.is_some() {
        ReferenceSourceType::Provisional
    } else {
        ReferenceSourceType::UserLocked
    };
    let mut changed_profile = false;
    let mut patches = Patches::default();
    let mut pages = BTreeMap::new();
    let mut seen = BTreeSet::new();
    manifest.parts.sort_by(|a, b| {
        (&a.character_id, &a.state_id, &a.part).cmp(&(&b.character_id, &b.state_id, &b.part))
    });
    // Drop every replaced target list before allocating labels, including swaps within one state.
    for part in manifest.parts.iter().filter(|part| part.replace_targets) {
        if let Some(state) = proposal.characters.iter_mut().find(|state| {
            state.character_id == part.character_id && state.state_id == part.state_id
        }) {
            state
                .anchors
                .retain(|a| a.scope.is_none() || a.swatch_key != part.part);
        }
    }
    for part in &manifest.parts {
        for key in [&part.character_id, &part.state_id, &part.part] {
            PageId::new(key.as_str())?;
        }
        if !seen.insert((&part.character_id, &part.state_id, &part.part)) {
            return Err(invalid("duplicate character/state/part"));
        }
        let materials = part
            .images
            .iter()
            .map(|s| patches.sample(dir, part, s, source_type))
            .collect::<ColorizerResult<Vec<_>>>()?;
        if let Some(cast) = &cast {
            for material in &materials {
                cast.material_source(&part.character_id, &part.state_id, material)?;
            }
        }
        let index = proposal
            .characters
            .iter()
            .position(|s| s.character_id == part.character_id && s.state_id == part.state_id);
        let state = match index {
            Some(i) => &mut proposal.characters[i],
            None => {
                proposal.characters.push(CharacterState {
                    character_id: part.character_id.clone(),
                    state_id: part.state_id.clone(),
                    aliases: vec![],
                    distinguishing_features: vec![],
                    anchors: vec![],
                    swatches: BTreeMap::new(),
                });
                proposal.characters.last_mut().expect("just inserted")
            }
        };
        let previous = state.swatches.get(&part.part);
        let key = pending_materials::profile_key(&part.character_id, &part.state_id, &part.part);
        let update = if report.is_none() {
            ProfileUpdate::Manual
        } else if let Some(old) = previous
            && old.status == ReviewStatus::Provisional
            && pending.profiles.get(&key) == Some(&pending_materials::profile_digest(old)?)
            && old.materials.iter().all(|m| {
                pending_ids.contains(m.ref_id.as_str()) && !published_ids.contains(&m.ref_id)
            })
        {
            ProfileUpdate::ExtendProvisional
        } else {
            ProfileUpdate::Attach
        };
        let swatch = propose_swatch(part, materials, previous, update)?;
        if report.is_some()
            && (previous.is_none() || update == ProfileUpdate::ExtendProvisional)
            && swatch
                .materials
                .iter()
                .all(|m| !published_ids.contains(&m.ref_id))
        {
            let digest = pending_materials::profile_digest(&swatch)?;
            if pending.profiles.get(&key) != Some(&digest) {
                pending.profiles.insert(key, digest);
                changed_profile = true;
            }
        }
        if let Some(locked) = &locked_palette {
            check_locked_part(locked, part, &swatch)?;
        }
        add_part(root, project, part, swatch, state, &mut pages)?;
    }
    proposal.content_sha256 =
        Sha256Digest::from_bytes(&serde_json::to_vec(&(base, &proposal.characters))?);
    let proposal_bytes = bounded_json_bytes(&proposal)?;
    let mut paths = vec![
        RelativeWorkPath::new(PROPOSAL)?,
        RelativeWorkPath::new(if report.is_some() {
            pending_materials::PENDING
        } else {
            pending_materials::BANK
        })?,
    ];
    let mut missing = Vec::new();
    if let Some((path, _)) = report {
        paths.push(path.clone());
    }
    for (name, data) in &patches.bytes {
        let rel = RelativeWorkPath::new(name)?;
        let dest = root.resolve(&rel)?;
        if dest.try_exists()? {
            if Sha256Digest::from_file(&dest)? != Sha256Digest::from_bytes(data) {
                return Err(ColorizerError::DigestMismatch(name.clone()));
            }
        } else {
            paths.push(rel);
            missing.push((dest, data));
        }
    }
    with_artifact_transaction(root, lock, &paths, || {
        for (dest, data) in missing {
            bytes(&dest, data)?;
        }
        if report.is_some() {
            patches
                .records
                .retain(|r| !published_ids.contains(&r.ref_id));
        }
        let staging_bank = if report.is_some() {
            &mut pending.bank
        } else {
            &mut *bank
        };
        let added = ingest_references(
            root,
            staging_bank,
            &ReferenceSubmission {
                schema_version: SCHEMA_VERSION,
                records: patches.records,
            },
        )?;
        let mut approved = proposal.clone();
        crate::material_bindings::approve(&mut approved);
        let mut review_bank = bank.clone();
        pending_materials::promote_used(
            root,
            &approved,
            &mut pending.clone(),
            &mut review_bank,
            None,
        )?;
        let locked = lock_palette(project, &approved, &review_bank)?;
        let cast_to_verify = report.and(cast.as_ref());
        crate::material_bindings::assignments(root, project, &locked, cast_to_verify, None)?;
        if !added.is_empty() || changed_profile {
            if report.is_some() {
                let encoded = bounded_json_bytes(&pending)?;
                bytes(&path(root, pending_materials::PENDING)?, &encoded)?;
            } else {
                crate::files::json(root, pending_materials::BANK, bank)?;
            }
        }
        bytes(&path(root, PROPOSAL)?, &proposal_bytes)?;
        if let Some((path, result)) = report {
            crate::files::json(root, path.as_str(), result)?;
        }
        Ok(json!({"added":added.len(),"proposal":proposal}))
    })
}
