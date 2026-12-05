//! Prepare visual packets and recheck them under the project lock before staging matches.
use crate::{
    character_import::{self, Manifest, Part, Source, Target},
    cmd_masks,
    files::*,
    material_bindings::ScopedPage,
};
use colorizer_ir::*;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const DIRECTORY: &str = "references/correspondence";

fn file_digest(root: &WorkRoot, name: &str) -> ColorizerResult<Option<Sha256Digest>> {
    let file = path(root, name)?;
    if file.try_exists()? {
        Ok(Some(Sha256Digest::from_bytes(&read_json_bytes(&file)?)))
    } else {
        Ok(None)
    }
}

fn reference(
    root: &WorkRoot,
    cast: Option<&cast::ApprovedCast>,
    source: CorrespondenceSource,
    output: &Diagnostics<'_>,
) -> ColorizerResult<PacketReference> {
    let (raster, sha256) = colorizer_io::read_character_image(&root.resolve(&source.path)?)?;
    if sha256 != source.sha256 {
        return Err(ColorizerError::DigestMismatch(source.path.to_string()));
    }
    let sheet = cast
        .map(|c| c.sheet_for(source.character_id.as_str(), source.state_id.as_str()))
        .transpose()?
        .flatten();
    let mut approved_views = Vec::new();
    if let Some(sheet) = sheet {
        if sheet.image.sha256 != sha256 {
            return Err(ColorizerError::DigestMismatch(format!(
                "approved color sheet for {}:{}",
                source.character_id, source.state_id
            )));
        }
        approved_views.extend(sheet.views.iter().map(|v| v.rect));
    }
    let dimensions = [raster.width(), raster.height()];
    let oriented = output.asset(format!("reference-{sha256}.png"), || raster)?;
    Ok(PacketReference {
        source,
        oriented,
        dimensions,
        approved_views,
    })
}

/// Diagnostics are written only during preparation. Import reads the bound diagnostic bytes.
enum Diagnostics<'a> {
    Stage(&'a Path),
    Verify(&'a WorkRoot, &'a str),
}
impl Diagnostics<'_> {
    fn asset(
        &self,
        name: String,
        render: impl FnOnce() -> DynamicImage,
    ) -> ColorizerResult<CorrespondenceAsset> {
        let filename = RelativeWorkPath::new(name)?;
        let full = match self {
            Self::Stage(dir) => {
                let full = dir.join(filename.as_str());
                render()
                    .save_with_format(&full, ImageFormat::Png)
                    .map_err(|e| invalid(e.to_string()))?;
                full
            }
            Self::Verify(root, dir) => path(root, format!("{dir}/{filename}"))?,
        };
        Ok(CorrespondenceAsset {
            path: filename,
            sha256: Sha256Digest::from_file(full)?,
        })
    }
}

fn label_rgb(label: u16) -> [u8; 3] {
    // The odd multiplier permutes 24-bit RGB values, providing a unique legend per label.
    let color = u32::from(label).wrapping_mul(0x9e3779);
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

fn detail_rect(
    [x, y, w, h]: CorrespondenceRect,
    [width, height]: [u32; 2],
) -> Option<CorrespondenceRect> {
    if w > 64 || h > 64 {
        return None;
    }
    let left = x.saturating_sub(8);
    let top = y.saturating_sub(8);
    Some([
        left,
        top,
        (x + w).saturating_add(8).min(width) - left,
        (y + h).saturating_add(8).min(height) - top,
    ])
}

struct Selection<'a> {
    batch: usize,
    batch_size: usize,
    visited: usize,
    assignments: &'a [CorrespondenceAssignment],
}

fn page_snapshot(
    root: &WorkRoot,
    page: &Page,
    selection: &mut Selection<'_>,
    output: &Diagnostics<'_>,
) -> ColorizerResult<CorrespondencePage> {
    if page.classification == PageClassification::Colored {
        return Err(invalid("select editable project pages for correspondence"));
    }
    let raster = source(root, page)?;
    let dimensions = [page.width, page.height];
    let (masks, buffers, evidence) = cmd_masks::load(root, page)?;
    let known: BTreeSet<_> = evidence.regions.iter().map(|r| r.label).collect();
    let mut editable = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for (i, &label) in buffers.r.iter().enumerate().filter(|(_, v)| **v != 0) {
        if !known.contains(&label) {
            return Err(invalid("label raster missing region evidence"));
        }
        let x = (i % page.width as usize) as u32;
        let y = (i / page.width as usize) as u32;
        if buffers.protected(i) || buffers.a[i] == 0 || raster.get_pixel(x, y)[3] == 0 {
            excluded.insert(label);
        } else {
            editable.insert(label);
        }
    }
    if let Some(label) = editable.intersection(&excluded).next() {
        return Err(invalid(format!(
            "page {} label {label} contains active and inactive pixels; use masks refine or an evidence-backed masks revise, then prepare a fresh packet",
            page.page_id
        )));
    }
    for assignment in selection
        .assignments
        .iter()
        .filter(|a| a.page_id == page.page_id)
    {
        let [x, y] = assignment.page_point;
        if x >= page.width
            || y >= page.height
            || buffers.r[(y as usize) * page.width as usize + x as usize] != assignment.label
        {
            return Err(invalid(
                "page evidence point is not a member of the selected label",
            ));
        }
    }
    let labels = CorrespondenceAsset {
        path: masks.r_relpath.clone(),
        sha256: Sha256Digest::from_file(root.resolve(&masks.r_relpath)?)?,
    };
    let mask_rev = masks.revision;
    let mask_sha256 = masks.mask_sha256.clone();
    let scoped = ScopedPage::from_buffers(root, page, masks, &buffers, evidence)?;
    let mut regions = Vec::new();
    for &label in &editable {
        let batch = selection.visited / selection.batch_size + 1;
        selection.visited += 1;
        if batch != selection.batch {
            continue;
        }
        let scope = scoped.scope(label)?;
        let detail = detail_rect(scope.target.bounds, dimensions)
            .map(|page_rect| {
                let [x, y, w, h] = page_rect;
                let asset = output.asset(format!("{}-label-{label}.png", page.page_id), || {
                    raster.crop_imm(x, y, w, h)
                })?;
                Ok::<_, ColorizerError>(DetailCrop { asset, page_rect })
            })
            .transpose()?;
        regions.push(CorrespondenceRegion {
            label,
            bounds: scope.target.bounds,
            interior: scope.target.interior,
            membership_sha256: scope
                .membership_sha256
                .ok_or_else(|| invalid("missing membership digest"))?,
            overlay_rgb: label_rgb(label),
            detail,
        });
    }
    let selected: BTreeSet<_> = regions.iter().map(|r| r.label).collect();
    let overlay = output.asset(format!("{}-labels.png", page.page_id), || {
        let mut overlay = raster.to_rgba8();
        for (pixel, label) in overlay.pixels_mut().zip(&buffers.r) {
            if selected.contains(label) {
                let [r, g, b] = label_rgb(*label);
                *pixel = Rgba([r, g, b, 255]);
            }
        }
        overlay.into()
    })?;
    Ok(CorrespondencePage {
        page_id: page.page_id.clone(),
        dimensions,
        canonical: CorrespondenceAsset {
            path: page.canonical_relpath.clone(),
            sha256: page.canonical_sha256.clone(),
        },
        mask_rev,
        mask_sha256,
        labels,
        overlay,
        regions,
        region_evidence_sha256: Sha256Digest::from_file(path(
            root,
            format!("masks/{}.regions.json", page.page_id),
        )?)?,
    })
}

fn snapshot(
    root: &WorkRoot,
    project: &Project,
    mut sources: CorrespondenceSources,
    page_ids: BTreeSet<PageId>,
    mut selection: Selection<'_>,
    output: Diagnostics<'_>,
) -> ColorizerResult<CorrespondenceRequest> {
    if !(1..=CORRESPONDENCE_TARGET_LIMIT).contains(&selection.batch_size)
        || selection.batch == 0
        || !(1..=64).contains(&page_ids.len())
    {
        return Err(invalid(
            "select 1..64 unique pages, a positive batch number and a batch size of 1..256",
        ));
    }
    sources.validate()?;
    sources
        .sources
        .sort_by(|a, b| a.reference_id.cmp(&b.reference_id));
    let cast = cast::approved_cast(root, project)?;
    let references = sources
        .sources
        .into_iter()
        .map(|src| reference(root, cast.as_ref(), src, &output))
        .collect::<ColorizerResult<_>>()?;
    let mut pages = Vec::new();
    for id in page_ids {
        let page = project
            .pages
            .iter()
            .find(|p| p.page_id == id)
            .ok_or_else(|| invalid("unknown correspondence page"))?;
        pages.push(page_snapshot(root, page, &mut selection, &output)?);
    }
    let batch_count = selection.visited.div_ceil(selection.batch_size);
    if selection.batch > batch_count {
        return Err(invalid(format!(
            "selected pages contain {} editable labels ({batch_count} batches)",
            selection.visited
        )));
    }
    let mut request = CorrespondenceRequest {
        schema_version: SCHEMA_VERSION,
        request_id: Sha256Digest::from_bytes(b""),
        project_id: PageId::new(&project.project_id)?,
        batch: selection.batch,
        batch_size: selection.batch_size,
        batch_count,
        cast_packet_sha256: cast.as_ref().map(|c| c.packet_sha256().clone()),
        palette_revision: project.color_bible_rev,
        palette_sha256: file_digest(root, crate::cmd_palette::PALETTE)?,
        palette_proposal_sha256: file_digest(root, character_import::PROPOSAL)?,
        references,
        pages,
    };
    request.request_id = request.identity()?;
    request.validate()?;
    Ok(request)
}

fn checked_request(path: &Path, digest: &Sha256Digest) -> ColorizerResult<CorrespondenceRequest> {
    let bytes = read_json_bytes(path)?;
    if Sha256Digest::from_bytes(&bytes) != *digest {
        return Err(ColorizerError::DigestMismatch(
            "correspondence request bytes".into(),
        ));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) fn prepare(
    root: &WorkRoot,
    project: &Project,
    sources: &Path,
    pages: Vec<String>,
    batch: usize,
    batch_size: usize,
) -> ColorizerResult<Value> {
    let catalog: CorrespondenceSources = read(sources)?;
    catalog.validate()?;
    let mut ids = BTreeSet::new();
    for id in pages {
        if !ids.insert(PageId::new(id)?) {
            return Err(invalid("duplicate selected page"));
        }
    }
    let stage = tempfile::Builder::new()
        .prefix(".correspondence-")
        .tempdir_in(root.path())?;
    let request = snapshot(
        root,
        project,
        catalog,
        ids,
        Selection {
            batch,
            batch_size,
            visited: 0,
            assignments: &[],
        },
        Diagnostics::Stage(stage.path()),
    )?;
    let request_bytes = serde_json::to_vec_pretty(&request)?;
    if request_bytes.len() > 16 << 20 {
        return Err(invalid(
            "request exceeds the 16 MiB JSON limit; select fewer pages",
        ));
    }
    let sha256 = Sha256Digest::from_bytes(&request_bytes);
    let folder = format!("{DIRECTORY}/{}", request.request_id);
    let request_path = format!("{folder}/request.json");
    let dir = path(root, &folder)?;
    if dir.try_exists()? {
        checked_request(&path(root, &request_path)?, &sha256)?;
        // A repeat prepare must never hand back diagnostics changed after the first publication.
        for file in fs::read_dir(stage.path())? {
            let file = file?;
            let dest = path(
                root,
                format!("{folder}/{}", file.file_name().to_string_lossy()),
            )?;
            if Sha256Digest::from_file(dest)? != Sha256Digest::from_file(file.path())? {
                return Err(ColorizerError::DigestMismatch(
                    "existing correspondence diagnostic".into(),
                ));
            }
        }
    } else {
        bytes(&stage.path().join("request.json"), &request_bytes)?;
        fs::create_dir_all(path(root, DIRECTORY)?)?;
        fs::rename(stage.path(), dir)?;
    }
    Ok(
        json!({"request_id":request.request_id,"request_sha256":sha256,"request_path":request_path,
        "batch":batch,"batch_count":request.batch_count,"proposal_generated":false}),
    )
}

type PartKey = (PageId, PageId, PageId);
#[derive(Default)]
struct Group {
    crops: BTreeSet<ReferenceCrop>,
    targets: Vec<Target>,
}

fn manifest(
    request: &CorrespondenceRequest,
    result: &CorrespondenceResult,
) -> ColorizerResult<Manifest> {
    let references: BTreeMap<_, _> = request
        .references
        .iter()
        .map(|r| (&r.source.reference_id, &r.source))
        .collect();
    let mut groups = BTreeMap::<PartKey, Group>::new();
    for a in result
        .assignments
        .iter()
        .filter(|a| a.decision == CorrespondenceDecision::Proposed)
    {
        let group = groups
            .entry((a.character_id.clone(), a.state_id.clone(), a.part.clone()))
            .or_default();
        let sample = &a.references[0];
        let id = material_reference_id(
            a.character_id.as_str(),
            a.state_id.as_str(),
            a.part.as_str(),
            &references[&sample.reference_id].sha256,
            sample.crop,
        )?;
        group.targets.push(Target {
            page_id: a.page_id.clone(),
            label: a.label,
            sample_id: Some(id),
            confidence: a.confidence.map(|confidence| confidence as f32),
        });
        group.crops.extend(a.references.iter().cloned());
    }
    let parts = groups
        .into_iter()
        .map(|((character, state, part), group)| {
            let images = group
                .crops
                .into_iter()
                .map(|c| {
                    let source = references[&c.reference_id];
                    Source {
                        path: source.path.clone(),
                        sha256: Some(source.sha256.clone()),
                        crop: Some(c.crop),
                    }
                })
                .collect();
            Part {
                character_id: character.to_string(),
                state_id: state.to_string(),
                part: part.to_string(),
                images,
                targets: group.targets,
                replace_existing: false,
                replace_targets: false,
            }
        })
        .collect();
    Ok(Manifest {
        schema_version: SCHEMA_VERSION,
        parts,
    })
}

fn check_unresolved_draft_anchors(
    root: &WorkRoot,
    project: &Project,
    result: &CorrespondenceResult,
) -> ColorizerResult<()> {
    let unresolved: BTreeSet<_> = result
        .unresolved
        .iter()
        .filter_map(|u| u.label.map(|label| (&u.page_id, label)))
        .chain(
            result
                .assignments
                .iter()
                .filter(|a| a.decision == CorrespondenceDecision::Unresolved)
                .map(|a| (&a.page_id, a.label)),
        )
        .collect();
    if unresolved.is_empty() {
        return Ok(());
    }
    let draft: Option<ColorBible> = optional(&path(root, character_import::PROPOSAL)?)?;
    let Some(draft) = draft.filter(|p| p.revision == project.color_bible_rev.unwrap_or_default())
    else {
        return Ok(());
    };
    let mut scopes_by_page = BTreeMap::<_, Vec<_>>::new();
    for anchor in draft
        .characters
        .iter()
        .flat_map(|s| &s.anchors)
        .filter(|a| !a.verified)
    {
        if let Some(scope) = &anchor.scope
            && unresolved.contains(&(&scope.page_id, scope.target.label))
        {
            scopes_by_page
                .entry(&scope.page_id)
                .or_default()
                .push(scope);
        }
    }
    for (id, scopes) in scopes_by_page {
        let page = project
            .pages
            .iter()
            .find(|p| &p.page_id == id)
            .ok_or_else(|| invalid("unknown correspondence page"))?;
        let current = ScopedPage::load(root, page)?;
        for scope in scopes {
            if current.scope_is_current(scope)? {
                return Err(ColorizerError::Conflict(format!(
                    "page {id} label {} is unresolved but still has a draft material assignment; remove or correct its anchor with palette propose --file, then prepare a fresh packet",
                    scope.target.label
                )));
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
    proposal: &Path,
) -> ColorizerResult<Value> {
    let result: CorrespondenceResult = read(proposal)?;
    let folder = format!("{DIRECTORY}/{}", result.request_id);
    let request = checked_request(
        &path(root, format!("{folder}/request.json"))?,
        &result.request_sha256,
    )?;
    result.validate_against(&request)?;
    let sources = CorrespondenceSources {
        schema_version: SCHEMA_VERSION,
        sources: request
            .references
            .iter()
            .map(|r| r.source.clone())
            .collect(),
    };
    let current = snapshot(
        root,
        project,
        sources,
        request.pages.iter().map(|p| p.page_id.clone()).collect(),
        Selection {
            batch: request.batch,
            batch_size: request.batch_size,
            visited: 0,
            assignments: &result.assignments,
        },
        Diagnostics::Verify(root, &folder),
    )?;
    if current != request {
        return Err(ColorizerError::Conflict(
            "stale correspondence evidence; prepare a fresh packet".into(),
        ));
    }
    check_unresolved_draft_anchors(root, project, &result)?;
    let report = RelativeWorkPath::new(format!("{folder}/mapping.json"))?;
    let manifest = manifest(&request, &result)?;
    let mut response = if manifest.parts.is_empty() {
        with_artifact_transaction(root, lock, std::slice::from_ref(&report), || {
            crate::files::json(root, report.as_str(), &result)
        })?;
        json!({"added":0})
    } else {
        character_import::stage(
            root,
            lock,
            project,
            bank,
            root.path(),
            manifest,
            Some((&report, &result)),
        )?
    };
    response["mapping_path"] = json!(report);
    response["unresolved_count"] = json!(
        result.unresolved.len()
            + result
                .assignments
                .iter()
                .filter(|a| a.decision == CorrespondenceDecision::Unresolved)
                .count()
    );
    Ok(response)
}
