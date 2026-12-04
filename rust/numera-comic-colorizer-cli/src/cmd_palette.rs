use crate::{cli::Palette, files::*, pending_materials};
use colorizer_ir::*;
use serde_json::{Value, json};
use std::path::Path;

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
    crate::files::json(
        root,
        format!("references/palette-{}.json", bible.revision),
        bible,
    )?;
    crate::files::json(root, PALETTE, bible)?;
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
        proposed.content_sha256 = Sha256Digest::from_bytes(&serde_json::to_vec(&(
            proposed.revision,
            &proposed.characters,
        ))?);
        crate::files::json(&root, "references/palette-proposal.json", &proposed)?;
        return value(proposed);
    }
    let mut pending = pending_materials::load(&root)?;
    let mut promoted = false;
    let mut publish = |project: &Project, mut proposal: ColorBible| {
        crate::material_bindings::approve(&mut proposal);
        promoted = pending_materials::promote_used(&root, &proposal, &mut pending, &mut bank)?;
        lock_palette(project, &proposal, &bank)
    };
    let mut remaining_draft = None;
    let mut affected = std::collections::BTreeMap::new();
    let (bible, appearance) = match action {
        Palette::Lock { file, .. } => {
            if p.color_bible_rev.is_some() {
                return Err(invalid("use palette revise for an existing locked palette"));
            }
            let proposal = match file {
                Some(f) => read(&f)?,
                None => read(&path(&root, "references/palette-proposal.json")?)?,
            };
            let locked = publish(&p, proposal)?;
            p.color_bible_rev = Some(locked.revision);
            (locked, None)
        }
        Palette::RebindMaterials { file, .. } => {
            let old: ColorBible = read(&path(&root, PALETTE)?)?;
            let file = file.unwrap_or(path(&root, "references/palette-proposal.json")?);
            let revised = publish(&p, read(&file)?)?;
            let deps: Vec<PaletteDependency> =
                optional(&path(&root, DEPENDENCIES)?)?.unwrap_or_default();
            affected = rebind_material_anchors(&mut p, &old, &revised, &deps)?;
            (revised, None)
        }
        Palette::Revise {
            file,
            character,
            state,
            swatch,
            ..
        } => {
            let old: ColorBible = read(&path(&root, PALETTE)?)?;
            let mut proposal = match file {
                Some(f) => read(&f)?,
                None if swatch.is_some() => old.clone(),
                None => {
                    let (selected, draft) =
                        crate::staged_palette::select(&root, &old, &character, &state)?;
                    remaining_draft = Some(draft);
                    selected
                }
            };
            if let Some(s) = swatch {
                change(&mut proposal, &character, &state, &s)?;
            }
            let revised = publish(&p, proposal)?;
            let deps: Vec<PaletteDependency> =
                optional(&path(&root, DEPENDENCIES)?)?.unwrap_or_default();
            affected = revise_character_palette(&mut p, &old, &revised, &character, &state, &deps)?;
            (revised, Some((character, state)))
        }
        Palette::Propose { .. } => return Err(invalid("unexpected palette action")),
    };
    let selected = appearance.as_ref().map(|(c, s)| (c.as_str(), s.as_str()));
    let (mut paths, assignments) = palette_paths(&root, &p, &bible, selected)?;
    let draft_update = if let (Some(draft), Some(named)) = (remaining_draft, selected) {
        paths.push(RelativeWorkPath::new(crate::character_import::PROPOSAL)?);
        Some(crate::staged_palette::remaining(&bible, draft, named)?)
    } else {
        None
    };
    let bank_updates = if promoted {
        paths.push(RelativeWorkPath::new(pending_materials::PENDING)?);
        paths.push(RelativeWorkPath::new(pending_materials::BANK)?);
        Some((bounded_json_bytes(&bank)?, bounded_json_bytes(&pending)?))
    } else {
        None
    };
    with_artifact_transaction(&root, &lock, &paths, || {
        if let Some(draft) = draft_update {
            bytes(&path(&root, crate::character_import::PROPOSAL)?, &draft)?;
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
    let new: ColorBible = read(&path(&root, format!("references/palette-{revision}.json"))?)?;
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
