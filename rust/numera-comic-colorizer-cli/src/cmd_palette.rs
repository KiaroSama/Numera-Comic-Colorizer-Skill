use crate::{character_import::PROPOSAL, cli::Palette, files::*, pending_materials};
use colorizer_ir::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) const PALETTE: &str = "color-bible.json";
pub(crate) const DEPENDENCIES: &str = "palette-dependencies.json";

fn style_scene(root: &WorkRoot, p: &mut Project) -> ColorizerResult<()> {
    if p.style_lock_rev.is_none() {
        let mut style = StyleLock {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            mode: StyleMode::SourceTonePreserving,
            line_preservation: true,
            saturation_range: [0., 1.],
            temperature_bias: 0.,
            shading_policy: "keep-source".into(),
            texture_policy: "keep-source".into(),
            highlight_policy: "keep-source".into(),
            background_policy: "keep-source".into(),
            calibration_pages: vec![],
            content_sha256: Sha256Digest::from_bytes(b""),
        };
        style.content_sha256 = style.calculate_digest()?;
        style.validate()?;
        crate::files::json(root, "style-lock.json", &style)?;
        p.style_lock_rev = Some(style.revision);
    }
    if p.scene_context_rev.is_none() {
        let scene = SceneContext {
            revision: 1,
            overrides: vec![],
        };
        crate::files::json(root, "scene-context.json", &scene)?;
        p.scene_context_rev = Some(scene.revision);
    }
    Ok(())
}

pub(crate) fn verify_reference_files(
    root: &WorkRoot,
    bible: &ColorBible,
    bank: &ReferenceBankFile,
) -> ColorizerResult<()> {
    // Metadata validation already checked that every requested ID exists and is approved.
    let mut required = BTreeSet::new();
    for state in &bible.characters {
        required.extend(
            state
                .anchors
                .iter()
                .map(|anchor| anchor.reference_id.as_str()),
        );
        for swatch in state.swatches.values() {
            required.extend(swatch.evidence_ids.iter().map(String::as_str));
        }
    }
    verify_reference_records(
        root,
        bank.records
            .iter()
            .filter(|record| required.contains(record.ref_id.as_str())),
    )
}

pub(crate) fn verify_reference_records<'a>(
    root: &WorkRoot,
    records: impl Iterator<Item = &'a ReferenceRecord>,
) -> ColorizerResult<()> {
    let mut verified = BTreeSet::new();
    for record in records {
        if verified.insert((&record.local_relpath, &record.sha256))
            && (!record.local_relpath.as_str().starts_with("references/")
                || Sha256Digest::from_bounded_file(
                    root.resolve(&record.local_relpath)?,
                    Page::MAX_INPUT_BYTES,
                )? != record.sha256)
        {
            return Err(ColorizerError::DigestMismatch(format!(
                "reference evidence {}",
                record.ref_id
            )));
        }
    }
    Ok(())
}

fn save(root: &WorkRoot, bible: &ColorBible) -> ColorizerResult<()> {
    let mut memory = format!("# Color memory\n\nPalette revision: {}\n", bible.revision);
    for c in &bible.characters {
        memory.push_str(&format!("\n## {} / {}\n", c.character_id, c.state_id));
        for swatch in c.swatches.values() {
            let [r, g, b] = swatch.srgb;
            memory.push_str(&format!(
                "\n- `{}`: `#{r:02X}{g:02X}{b:02X}` ({:?})",
                swatch.key, swatch.status
            ));
        }
        memory.push('\n');
    }
    let encoded = bounded_json_bytes(bible)?;
    bytes(
        &path(root, format!("references/palette-{}.json", bible.revision))?,
        &encoded,
    )?;
    bytes(&path(root, PALETTE)?, &encoded)?;
    bytes(&path(root, "color-memory.md")?, memory.as_bytes())
}

fn change(
    bible: &mut ColorBible,
    character: &str,
    state: &str,
    entry: &str,
) -> ColorizerResult<()> {
    let (key, color) = entry
        .split_once('=')
        .ok_or_else(|| invalid("swatch must use key=RRGGBB"))?;
    if color.len() != 6 || !color.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("swatch must use six hexadecimal digits"));
    }
    let state = bible
        .characters
        .iter_mut()
        .find(|c| c.character_id == character && c.state_id == state)
        .ok_or_else(|| invalid("unknown character state"))?;
    let swatch = state
        .swatches
        .get_mut(key)
        .ok_or_else(|| invalid("unknown swatch key"))?;
    let color = u32::from_str_radix(color, 16)
        .map_err(|_| invalid("invalid color"))?
        .to_be_bytes();
    swatch.srgb = [color[1], color[2], color[3]];
    swatch.linear_rgb = swatch.srgb.map(colorcore_rs::srgb_u8_to_linear);
    swatch.oklab = colorcore_rs::linear_srgb_to_oklab(swatch.linear_rgb);
    swatch.version = swatch
        .version
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("swatch revision".into()))?;
    Ok(())
}

fn proposal_digest(p: &ColorBible) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&(
        p.revision,
        &p.characters,
    ))?))
}

fn select_staged(
    root: &WorkRoot,
    current: &ColorBible,
    character: &str,
    state: &str,
) -> ColorizerResult<(ColorBible, ColorBible)> {
    let draft: ColorBible = read(&path(root, PROPOSAL)?)?;
    validate_staged(&draft, current.revision)?;
    let selected = |s: &CharacterState| s.character_id == character && s.state_id == state;
    let change = draft
        .characters
        .iter()
        .find(|s| selected(s))
        .ok_or_else(|| invalid("named appearance is absent from the staged palette"))?;
    let mut candidate = current.clone();
    if let Some(previous) = candidate.characters.iter_mut().find(|s| selected(s)) {
        previous.clone_from(change);
    } else {
        candidate.characters.push(change.clone());
    }
    Ok((candidate, draft))
}

fn validate_staged(draft: &ColorBible, revision: u64) -> ColorizerResult<()> {
    if draft.schema_version != SCHEMA_VERSION {
        return Err(invalid("unsupported staged palette schema"));
    }
    if draft.revision != revision {
        return Err(ColorizerError::StaleRevision {
            expected: revision,
            actual: draft.revision,
        });
    }
    if draft.locked || draft.content_sha256 != proposal_digest(draft)? {
        return Err(invalid(
            "staged palette changed; review and restage it with palette propose --file",
        ));
    }
    let mut seen = BTreeSet::new();
    if draft
        .characters
        .iter()
        .any(|s| !seen.insert((&s.character_id, &s.state_id)))
    {
        return Err(invalid("duplicate appearance in staged palette"));
    }
    Ok(())
}

pub(crate) fn discovery_draft(
    root: &WorkRoot,
    project: &Project,
) -> ColorizerResult<Option<ColorBible>> {
    let Some(draft) = optional::<ColorBible>(&path(root, PROPOSAL)?)? else {
        return Ok(None);
    };
    let revision = project.color_bible_rev.unwrap_or_default();
    // Earlier versions retained the consumed proposal after a first palette lock.
    if draft.revision.checked_add(1) == Some(revision) {
        validate_staged(&draft, draft.revision)?;
        let current: ColorBible = read(&path(root, PALETTE)?)?;
        current.validate_locked_revision(project.color_bible_rev)?;
        let mut consumed = draft.clone();
        crate::material_bindings::approve(&mut consumed);
        if consumed.characters == current.characters {
            return Ok(None);
        }
    }
    validate_staged(&draft, revision)?;
    Ok(Some(draft))
}

/// Keep published order for existing states. New staged states retain their review order.
fn rebase_staged(
    draft: ColorBible,
    published: &ColorBible,
    selected: (&str, &str),
) -> ColorizerResult<Vec<u8>> {
    let mut next = published.clone();
    next.locked = false;
    let positions: BTreeMap<_, _> = published
        .characters
        .iter()
        .enumerate()
        .map(|(i, s)| ((s.character_id.as_str(), s.state_id.as_str()), i))
        .collect();
    for state in draft.characters {
        let key = (state.character_id.as_str(), state.state_id.as_str());
        if key == selected {
            continue;
        }
        if let Some(&index) = positions.get(&key) {
            next.characters[index] = state;
        } else {
            next.characters.push(state);
        }
    }
    next.content_sha256 = proposal_digest(&next)?;
    bounded_json_bytes(&next)
}

pub(crate) fn run(action: Palette) -> ColorizerResult<Value> {
    let project_path = match &action {
        Palette::Propose { project, .. }
        | Palette::Lock { project, .. }
        | Palette::RebindMaterials { project, .. }
        | Palette::Revise { project, .. } => project,
    };
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
    let mut bank: ReferenceBankFile =
        optional(&path(&root, "references/bank.json")?)?.unwrap_or_default();
    if let Palette::Propose { file, .. } = action {
        let mut proposed: ColorBible = match file {
            Some(f) => read(&f)?,
            None => ColorBible {
                schema_version: SCHEMA_VERSION,
                revision: p.color_bible_rev.unwrap_or_default(),
                locked: false,
                characters: vec![],
                content_sha256: Sha256Digest::from_bytes(b"[]"),
            },
        };
        if proposed.schema_version != SCHEMA_VERSION
            || proposed.revision != p.color_bible_rev.unwrap_or_default()
        {
            return Err(invalid("palette proposal schema or base revision"));
        }
        proposed.locked = false;
        proposed.content_sha256 = proposal_digest(&proposed)?;
        bytes(&path(&root, PROPOSAL)?, &bounded_json_bytes(&proposed)?)?;
        return value(proposed);
    }
    let mut pending = pending_materials::load(&root)?;
    let mut promoted = false;
    let mut publish = |project: &Project,
                       mut proposal: ColorBible,
                       scope: Option<(&str, &str)>|
     -> ColorizerResult<ColorBible> {
        crate::material_bindings::approve(&mut proposal);
        promoted =
            pending_materials::promote_used(&root, &proposal, &mut pending, &mut bank, scope)?;
        let locked = lock_palette(project, &proposal, &bank)?;
        verify_reference_files(&root, &locked, &bank)?;
        Ok(locked)
    };
    let mut affected = std::collections::BTreeMap::new();
    let mut rebased_draft = None;
    let (bible, appearance) = match action {
        Palette::Lock { file, .. } => {
            if p.color_bible_rev.is_some() {
                return Err(invalid("use palette revise for an existing locked palette"));
            }
            let proposal = match file {
                Some(f) => read(&f)?,
                None => read(&path(&root, "references/palette-proposal.json")?)?,
            };
            let locked = publish(&p, proposal, None)?;
            p.color_bible_rev = Some(locked.revision);
            (locked, None)
        }
        Palette::RebindMaterials { file, .. } => {
            let old: ColorBible = read(&path(&root, PALETTE)?)?;
            old.validate_locked_revision(p.color_bible_rev)?;
            let file = file.unwrap_or(path(&root, "references/palette-proposal.json")?);
            let revised = publish(&p, read(&file)?, None)?;
            let deps: Vec<PaletteDependency> =
                optional(&path(&root, DEPENDENCIES)?)?.unwrap_or_default();
            affected = rebind_material_anchors(&mut p, &old, &revised, &deps)?;
            (revised, None)
        }
        Palette::Revise {
            file,
            from_staged,
            character,
            state,
            swatch,
            ..
        } => {
            let old: ColorBible = read(&path(&root, PALETTE)?)?;
            old.validate_locked_revision(p.color_bible_rev)?;
            let staged = from_staged || (file.is_none() && swatch.is_none());
            let (mut proposal, draft) = if staged {
                let (proposal, draft) = select_staged(&root, &old, &character, &state)?;
                (proposal, Some(draft))
            } else {
                (
                    match file {
                        Some(f) => read(&f)?,
                        None => old.clone(),
                    },
                    None,
                )
            };
            if let Some(s) = swatch {
                change(&mut proposal, &character, &state, &s)?;
            }
            let scope = (character.as_str(), state.as_str());
            let revised = publish(&p, proposal, staged.then_some(scope))?;
            let deps: Vec<PaletteDependency> =
                optional(&path(&root, DEPENDENCIES)?)?.unwrap_or_default();
            affected = revise_character_palette(&mut p, &old, &revised, &character, &state, &deps)?;
            if let Some(draft) = draft {
                rebased_draft = Some(rebase_staged(draft, &revised, scope)?);
            }
            (revised, Some((character, state)))
        }
        Palette::Propose { .. } => return Err(invalid("unexpected palette action")),
    };
    let selected = appearance.as_ref().map(|(c, s)| (c.as_str(), s.as_str()));
    let (mut paths, assignments) = palette_paths(&root, &p, &bible, selected)?;
    if rebased_draft.is_some() {
        paths.push(RelativeWorkPath::new(PROPOSAL)?);
    }
    let bank_updates = if promoted {
        paths.push(RelativeWorkPath::new(pending_materials::PENDING)?);
        paths.push(RelativeWorkPath::new(pending_materials::BANK)?);
        Some((bounded_json_bytes(&bank)?, bounded_json_bytes(&pending)?))
    } else {
        None
    };
    with_artifact_transaction(&root, &lock, &paths, || {
        if let Some(draft) = rebased_draft {
            bytes(&path(&root, PROPOSAL)?, &draft)?;
        }
        if let Some((published, remaining)) = bank_updates {
            bytes(&path(&root, pending_materials::BANK)?, &published)?;
            bytes(&path(&root, pending_materials::PENDING)?, &remaining)?;
        }
        for regions in assignments.values() {
            colorizer_review::write_region_evidence(&root, regions)?;
        }
        style_scene(&root, &mut p)?;
        save(&root, &bible)?;
        let p = commit_project_with_lock(&root, &p, &lock)?;
        Ok(json!({"palette":bible,"project_revision":p.revision,"affected":affected}))
    })
}

type Assignments = std::collections::BTreeMap<PageId, colorizer_review::RegionEvidence>;
fn palette_paths(
    root: &WorkRoot,
    project: &Project,
    bible: &ColorBible,
    appearance: Option<(&str, &str)>,
) -> ColorizerResult<(Vec<RelativeWorkPath>, Assignments)> {
    let has_materials = bible.characters.iter().any(|state| {
        appearance.is_none_or(|(c, s)| c == state.character_id && s == state.state_id)
            && state
                .swatches
                .values()
                .any(|swatch| !swatch.materials.is_empty())
    });
    let approval = if has_materials {
        cast::approved_cast(root, project)?
    } else {
        None
    };
    let assignments =
        crate::material_bindings::assignments(root, project, bible, approval.as_ref(), appearance)?;
    let revision = bible.revision;
    let paths = [
        PALETTE.to_owned(),
        "color-memory.md".into(),
        "style-lock.json".into(),
        "scene-context.json".into(),
        format!("references/palette-{revision}.json"),
    ]
    .into_iter()
    .chain(
        assignments
            .keys()
            .map(|id| format!("masks/{id}.regions.json")),
    )
    .map(RelativeWorkPath::new)
    .collect::<ColorizerResult<Vec<_>>>()?;
    Ok((paths, assignments))
}

pub(crate) fn recolor(
    project_path: &Path,
    character: &str,
    state: &str,
    revision: u64,
) -> ColorizerResult<Value> {
    let root = open(project_path)?;
    let lock = root.lock()?;
    let mut p = load_project_unlocked(&root)?;
    let old: ColorBible = read(&path(&root, PALETTE)?)?;
    old.validate_locked_revision(p.color_bible_rev)?;
    let new: ColorBible = read(&path(&root, format!("references/palette-{revision}.json"))?)?;
    new.validate_locked_revision(Some(revision))?;
    let bank = optional(&path(&root, pending_materials::BANK)?)?.unwrap_or_default();
    validate_palette_evidence(&p, &new, &bank)?;
    verify_reference_files(&root, &new, &bank)?;

    let deps: Vec<PaletteDependency> = optional(&path(&root, DEPENDENCIES)?)?.unwrap_or_default();
    let affected = revise_character_palette(&mut p, &old, &new, character, state, &deps)?;
    let (paths, assignments) = palette_paths(&root, &p, &new, Some((character, state)))?;
    with_artifact_transaction(&root, &lock, &paths, || {
        for regions in assignments.values() {
            colorizer_review::write_region_evidence(&root, regions)?;
        }
        save(&root, &new)?;
        commit_project_with_lock(&root, &p, &lock)?;
        Ok(json!({"palette_revision":new.revision,"affected":affected}))
    })
}
