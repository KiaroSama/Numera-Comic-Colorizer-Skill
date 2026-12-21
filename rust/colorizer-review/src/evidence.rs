use std::collections::{BTreeMap, BTreeSet};

use colorcore_rs::{CanonicalImage, MaskBuffers};
use colorizer_ir::{
    ArtifactRole, ColorBible, ColorLayer, ColorMode, ColorizerError, ColorizerResult,
    DefectFinding, MaskSet, Page, PageClassification, PageId, Project, RelativeWorkPath,
    RenderJobRequest, ResultArtifact, SceneContext, SceneLightingOverride, Sha256Digest, StyleLock,
    ValidatedCandidate, WorkRoot,
};
use serde::{Deserialize, Serialize};

use crate::files::{self, invalid, json, path, timestamp};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionEvidence {
    pub schema_version: u32,
    pub page_id: PageId,
    pub mask_rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_sha256: Option<Sha256Digest>,
    pub regions: Vec<RequiredRegion>,
    #[serde(default)]
    pub findings: Vec<DefectFinding>,
    #[serde(default)]
    pub bubble_bounds: Vec<[u32; 4]>,
    #[serde(default)]
    pub text_bounds: Vec<[u32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredRegion {
    pub label: u16,
    pub bounds: [u32; 4],
    pub required: bool,
    pub resolved: bool,
    pub character_id: Option<String>,
    pub state_id: Option<String>,
    pub swatch_key: Option<String>,
    pub srgb: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderEvidence {
    pub schema_version: u32,
    pub page_id: PageId,
    pub rendered_rev: u64,
    pub original_sha256: Sha256Digest,
    pub canonical_sha256: Sha256Digest,
    pub mask_rev: u64,
    pub color_bible_rev: u64,
    pub style_lock_rev: u64,
    pub scene_context_rev: u64,
    pub rendered_relpath: RelativeWorkPath,
    pub rendered_sha256: Sha256Digest,
    pub source_candidate_relpath: Option<RelativeWorkPath>,
    pub source_candidate_sha256: Option<Sha256Digest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_render_job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_attempt_id: Option<String>,
    pub mask_sha256: Sha256Digest,
    pub layer_sha256: Sha256Digest,
    pub palette_sha256: Sha256Digest,
    pub style_sha256: Sha256Digest,
    pub scene_sha256: Sha256Digest,
    pub region_map_sha256: Sha256Digest,
    pub worker_id: String,
    pub authored_utc: String,
    #[serde(default)]
    pub prior_workers: Vec<String>,
    pub verified_original: bool,
}

pub fn write_region_evidence(root: &WorkRoot, evidence: &RegionEvidence) -> ColorizerResult<()> {
    files::write_bounded_json(
        &path(root, format!("masks/{}.regions.json", evidence.page_id))?,
        evidence,
    )
}

pub fn write_render_evidence(root: &WorkRoot, evidence: &RenderEvidence) -> ColorizerResult<()> {
    files::atomic_json(
        &path(root, format!("rendered/{}.evidence.json", evidence.page_id))?,
        evidence,
    )
}

pub fn build_render_evidence(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
    worker_id: &str,
    prior_workers: Vec<String>,
    candidate: Option<&ValidatedCandidate>,
) -> ColorizerResult<RenderEvidence> {
    build_render_evidence_with_mask_budget(
        project,
        root,
        page_id,
        worker_id,
        prior_workers,
        candidate,
        None,
    )
}

/// Build the same evidence while bounding the encoded and decoder mask buffers.
pub fn build_render_evidence_with_mask_budget(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
    worker_id: &str,
    prior_workers: Vec<String>,
    candidate: Option<&ValidatedCandidate>,
    mask_buffer_budget: Option<u64>,
) -> ColorizerResult<RenderEvidence> {
    let page = files::page(project, page_id)?;
    source_digests(root, page)?;
    let inputs = EditInputs::from_masks(
        project,
        root,
        page,
        load_masks_with_budget(root, page, mask_buffer_budget)?,
    )?;
    let (candidate_path, candidate_digest, verified_original) = match candidate {
        Some(item) => {
            if item
                .artifact
                .sha256
                .as_ref()
                .is_some_and(|sha| sha != &item.sha256)
                || Sha256Digest::from_bounded_file(
                    root.resolve(&item.artifact.relpath)?,
                    ResultArtifact::MAX_BYTES,
                )? != item.sha256
            {
                return Err(ColorizerError::DigestMismatch("original candidate".into()));
            }
            (
                Some(item.artifact.relpath.clone()),
                Some(item.sha256.clone()),
                item.artifact.is_original,
            )
        }
        None => (None, None, true),
    };
    Ok(RenderEvidence {
        schema_version: 1,
        page_id: page_id.clone(),
        rendered_rev: required_rev(page.rendered_rev, "rendered revision")?,
        original_sha256: page.original_sha256.clone(),
        canonical_sha256: page.canonical_sha256.clone(),
        mask_rev: required_rev(page.mask_rev, "mask revision")?,
        color_bible_rev: inputs.layer_palette_rev,
        style_lock_rev: required_rev(project.style_lock_rev, "style revision")?,
        scene_context_rev: project
            .scene_context_rev
            .ok_or_else(|| invalid("missing scene revision"))?,
        rendered_relpath: RelativeWorkPath::new(format!("rendered/{page_id}.png"))?,
        source_candidate_relpath: candidate_path,
        source_candidate_sha256: candidate_digest,
        source_render_job_id: candidate.map(|item| item.render_job_id.clone()),
        source_attempt_id: candidate.map(|item| item.attempt_id.clone()),
        rendered_sha256: inputs.rendered_sha256,
        mask_sha256: inputs.mask_sha256,
        layer_sha256: inputs.layer_sha256,
        palette_sha256: inputs.palette_sha256,
        style_sha256: inputs.style_sha256,
        scene_sha256: inputs.scene_sha256,
        region_map_sha256: inputs.region_map_sha256,
        worker_id: worker_id.to_owned(),
        authored_utc: files::now()?,
        prior_workers,
        verified_original,
    })
}

/// Check a rendered page's dependencies and author after the caller verifies
/// the source digests. Return the decoded masks for checking the workspace census.
pub fn verify_render_evidence(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
) -> ColorizerResult<(RenderEvidence, MaskBuffers, RegionEvidence)> {
    let mut inputs = EditInputs::load(project, root, page)?;
    let author = inputs.author(project, root, page)?;
    Ok((author, inputs.masks, inputs.regions))
}

pub(crate) struct EditInputs {
    mode: ColorMode,
    pub masks: MaskBuffers,
    pub regions: RegionEvidence,
    pub palette: ColorBible,
    pub layer_palette_rev: u64,
    pub style: StyleLock,
    pub rendered_sha256: Sha256Digest,
    pub mask_sha256: Sha256Digest,
    pub layer_sha256: Sha256Digest,
    pub palette_sha256: Sha256Digest,
    pub style_sha256: Sha256Digest,
    pub scene_sha256: Sha256Digest,
    pub scene_rev: u64,
    pub scene_lighting: Option<SceneLightingOverride>,
    pub region_map_sha256: Sha256Digest,
}

pub(crate) struct Current {
    pub source: CanonicalImage,
    pub output: CanonicalImage,
    pub edit: Option<EditInputs>,
    pub author: Option<RenderEvidence>,
}

pub(crate) fn passthrough(page: &Page) -> bool {
    page.classification == PageClassification::Colored
        && page.layer_rev.is_none()
        && page.rendered_rev.is_none()
}

impl Current {
    pub(crate) fn load(project: &Project, root: &WorkRoot, page: &Page) -> ColorizerResult<Self> {
        Self::load_in_pass(project, root, page, &mut SourceDigests::default())
    }

    pub(crate) fn load_in_pass(
        project: &Project,
        root: &WorkRoot,
        page: &Page,
        digests: &mut SourceDigests,
    ) -> ColorizerResult<Self> {
        digests.verify(root, page)?;
        let source = files::canonical(
            &root.resolve(&page.canonical_relpath)?,
            page,
            &page.canonical_sha256,
            Page::MAX_INPUT_BYTES,
        )?;
        if passthrough(page) {
            return Ok(Self {
                output: source.clone(),
                source,
                edit: None,
                author: None,
            });
        }
        let mut edit = EditInputs::load(project, root, page)?;
        let author = edit.author(project, root, page)?;
        let output = files::canonical(
            &rendered_path(root, &page.page_id)?,
            page,
            &author.rendered_sha256,
            Page::MAX_PNG_BYTES,
        )?;
        Ok(Self {
            source,
            output,
            edit: Some(edit),
            author: Some(author),
        })
    }
}

pub(crate) fn source_digests(root: &WorkRoot, page: &Page) -> ColorizerResult<()> {
    SourceDigests::default().verify(root, page)
}

/// Reuse checked original bytes only within a caller's locked verification pass.
#[derive(Default)]
pub(crate) struct SourceDigests {
    originals: BTreeMap<(std::path::PathBuf, u64), Sha256Digest>,
    #[cfg(test)]
    pub(crate) original_reads: usize,
    #[cfg(test)]
    pub(crate) canonical_reads: usize,
}

impl SourceDigests {
    pub(crate) fn verify(&mut self, root: &WorkRoot, page: &Page) -> ColorizerResult<()> {
        let key = (
            root.resolve(&page.original_relpath)?,
            page.original_byte_limit(),
        );
        let original = match self.originals.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let digest = files::digest(&entry.key().0, entry.key().1)?;
                #[cfg(test)]
                {
                    self.original_reads += 1;
                }
                if digest != page.original_sha256 {
                    return Err(ColorizerError::DigestMismatch(
                        page.original_relpath.to_string(),
                    ));
                }
                entry.insert(digest)
            }
        };
        if *original != page.original_sha256 {
            return Err(ColorizerError::DigestMismatch(
                page.original_relpath.to_string(),
            ));
        }
        #[cfg(test)]
        {
            self.canonical_reads += 1;
        }
        if files::digest(
            &root.resolve(&page.canonical_relpath)?,
            Page::MAX_INPUT_BYTES,
        )? != page.canonical_sha256
        {
            return Err(ColorizerError::DigestMismatch(
                page.canonical_relpath.to_string(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn rendered_path(
    root: &WorkRoot,
    page_id: &PageId,
) -> ColorizerResult<std::path::PathBuf> {
    path(root, format!("rendered/{page_id}.png"))
}

pub(crate) fn load_masks(root: &WorkRoot, page: &Page) -> ColorizerResult<(MaskSet, MaskBuffers)> {
    load_masks_with_budget(root, page, None)
}

fn load_masks_with_budget(
    root: &WorkRoot,
    page: &Page,
    mask_buffer_budget: Option<u64>,
) -> ColorizerResult<(MaskSet, MaskBuffers)> {
    let masks: MaskSet = json(&path(root, format!("masks/{}.json", page.page_id))?)?;
    let (rasters, _) = match mask_buffer_budget {
        Some(bytes) => colorizer_vision::masks::load_verified_masks_with_buffer_budget(
            root, page, &masks, bytes,
        )?,
        None => colorizer_vision::masks::load_verified_masks(root, page, &masks)?,
    };
    Ok((masks, rasters))
}

/// Matches the mask producer's canonical decoded-raster digest.
pub fn mask_digest(
    page: &Page,
    revision: u64,
    buffers: &MaskBuffers,
) -> ColorizerResult<Sha256Digest> {
    colorizer_ir::mask_digest(
        page,
        revision,
        [&buffers.p, &buffers.e, &buffers.u, &buffers.a],
        &buffers.r,
        None,
    )
}

pub fn layer_digest(root: &WorkRoot, layer: &ColorLayer) -> ColorizerResult<Sha256Digest> {
    // Composition writes three floats and one alpha byte per pixel.
    // Older layers may refer to a PNG mask for their alpha plane.
    let field_limit = files::PAGE_PIXEL_LIMIT * size_of::<[f32; 3]>() as u64;
    let alpha_limit = if layer.alpha_relpath.as_str().ends_with(".alpha") {
        files::PAGE_PIXEL_LIMIT
    } else {
        Page::MAX_PNG_BYTES
    };
    let field = files::digest(&root.resolve(&layer.field_relpath)?, field_limit)?;
    let alpha = files::digest(&root.resolve(&layer.alpha_relpath)?, alpha_limit)?;
    files::ordered_digest(&[field, alpha])
}

mod palette_scope;
use palette_scope::scope_palette;

impl EditInputs {
    pub(crate) fn scoped_character_states(&self) -> &[colorizer_ir::CharacterState] {
        &self.palette.characters
    }

    pub(crate) fn load(project: &Project, root: &WorkRoot, page: &Page) -> ColorizerResult<Self> {
        Self::from_masks(project, root, page, load_masks(root, page)?)
    }

    pub(crate) fn from_masks(
        project: &Project,
        root: &WorkRoot,
        page: &Page,
        (manifest, masks): (MaskSet, MaskBuffers),
    ) -> ColorizerResult<Self> {
        let region_path = path(root, format!("masks/{}.regions.json", page.page_id))?;
        let region_bytes = files::read(&region_path, files::METADATA_LIMIT)?;
        let mut regions: RegionEvidence = serde_json::from_slice(&region_bytes)?;
        if regions.schema_version != 1
            || regions.page_id != page.page_id
            || regions.mask_rev != manifest.revision
            || regions
                .mask_sha256
                .as_ref()
                .is_some_and(|hash| hash != &manifest.mask_sha256)
        {
            return Err(invalid("region map page or mask revision is stale"));
        }
        let editable_ratio = manifest.reviewed_artwork.as_ref().map_or(
            manifest.coverage.editable_ratio,
            colorizer_ir::ArtworkCoverage::editable_ratio,
        );
        if !passthrough(page)
            && editable_ratio < colorizer_ir::DEFAULT_EDITABLE_COVERAGE_FLOOR
            && !regions.findings.iter().any(|finding| {
                finding.code == colorizer_ir::DefectCode::RegionUnresolved
                    && finding.region_id.is_none()
            })
        {
            regions.findings.push(colorizer_ir::DefectFinding {
                code: colorizer_ir::DefectCode::RegionUnresolved,
                severity: colorizer_ir::FindingSeverity::HardFail,
                page_id: page.page_id.clone(),
                region_id: None,
                message:
                    "Editable coverage is below policy; review protection and required artwork."
                        .into(),
                measured_value: Some(f64::from(editable_ratio)),
                threshold: Some(f64::from(colorizer_ir::DEFAULT_EDITABLE_COVERAGE_FLOOR)),
            });
        }
        regions.validate(page)?;
        let layer: ColorLayer = json(&path(root, format!("layers/{}.json", page.page_id))?)?;
        if layer.page_id != page.page_id
            || layer.algorithm_version != colorcore_rs::COMPOSE_ALGORITHM_VERSION
            || layer.source_sha256 != page.canonical_sha256
            || Some(layer.revision) != page.layer_rev
            || layer.mask_rev != manifest.revision
            || layer.palette_rev == 0
            || Some(layer.palette_rev) > project.color_bible_rev
            || Some(layer.style_rev) != project.style_lock_rev
            || Some(layer.scene_rev) != project.scene_context_rev
            || layer.layer_sha256 != layer_digest(root, &layer)?
        {
            return Err(invalid(
                "color layer inputs, revisions, or digest are stale",
            ));
        }
        let palette: ColorBible = json(&path(root, "color-bible.json")?)?;
        let (style, style_sha256): (StyleLock, _) = context_file(root, "style-lock.json")?;
        let (scene, scene_sha256): (SceneContext, _) = context_file(root, "scene-context.json")?;
        style.validate()?;
        let scene_lighting = scene.lighting_for(&page.page_id)?.cloned();
        if palette.schema_version != 1
            || !palette.locked
            || Some(palette.revision) != project.color_bible_rev
            || palette.content_sha256
                != Sha256Digest::from_bytes(&serde_json::to_vec(&(
                    palette.revision,
                    &palette.characters,
                ))?)
            || style.revision != layer.style_rev
            || scene.revision != layer.scene_rev
        {
            return Err(invalid("palette, style, or scene revision is stale"));
        }
        // The review pack must show the same character states that its digest binds.
        let (palette, palette_sha256) = scope_palette(palette, &regions)?;
        Ok(Self {
            mode: layer.mode,
            masks,
            regions,
            palette,
            layer_palette_rev: layer.palette_rev,
            style,
            rendered_sha256: files::digest(
                &rendered_path(root, &page.page_id)?,
                Page::MAX_PNG_BYTES,
            )?,
            mask_sha256: manifest.mask_sha256,
            layer_sha256: layer.layer_sha256,
            palette_sha256,
            style_sha256,
            scene_sha256,
            scene_rev: scene.revision,
            scene_lighting,
            region_map_sha256: Sha256Digest::from_bytes(&region_bytes),
        })
    }

    pub(crate) fn author(
        &mut self,
        project: &Project,
        root: &WorkRoot,
        page: &Page,
    ) -> ColorizerResult<RenderEvidence> {
        let evidence: RenderEvidence = json(&path(
            root,
            format!("rendered/{}.evidence.json", page.page_id),
        )?)?;
        if evidence.palette_sha256 != self.palette_sha256 && self.palette.characters.is_empty() {
            // Older anonymous-page reviews displayed the entire layer-time palette.
            let historical_path = if self.layer_palette_rev == self.palette.revision {
                "color-bible.json".to_owned()
            } else {
                format!("references/palette-{}.json", self.layer_palette_rev)
            };
            let historical: ColorBible = json(&path(root, historical_path)?).map_err(|_| {
                invalid(
                    "historical anonymous-page palette is missing; rerender and review the page",
                )
            })?;
            historical.validate_locked_revision(Some(self.layer_palette_rev))?;
            let digest = Sha256Digest::from_bytes(&serde_json::to_vec(&(
                historical.locked,
                &historical.characters,
            ))?);
            if digest != evidence.palette_sha256 {
                return Err(invalid(
                    "historical anonymous-page palette differs; rerender and review the page",
                ));
            }
            self.palette = historical;
            self.palette_sha256 = digest;
        }
        if evidence.schema_version != 1
            || evidence.page_id != page.page_id
            || Some(evidence.rendered_rev) != page.rendered_rev
            || evidence.original_sha256 != page.original_sha256
            || evidence.canonical_sha256 != page.canonical_sha256
            || Some(evidence.mask_rev) != page.mask_rev
            || evidence.color_bible_rev != self.layer_palette_rev
            || evidence.style_lock_rev != self.style.revision
            || evidence.scene_context_rev != self.scene_rev
            || evidence.rendered_relpath.as_str() != format!("rendered/{}.png", page.page_id)
            || evidence.rendered_sha256 != self.rendered_sha256
            || evidence.mask_sha256 != self.mask_sha256
            || evidence.layer_sha256 != self.layer_sha256
            || evidence.palette_sha256 != self.palette_sha256
            || evidence.style_sha256 != self.style_sha256
            || evidence.scene_sha256 != self.scene_sha256
            || evidence.region_map_sha256 != self.region_map_sha256
            || !valid_worker(&evidence.worker_id)
            || evidence
                .prior_workers
                .iter()
                .any(|worker| !valid_worker(worker))
        {
            return Err(ColorizerError::DigestMismatch("render evidence".into()));
        }
        match (
            self.mode,
            &evidence.source_candidate_relpath,
            &evidence.source_candidate_sha256,
        ) {
            (ColorMode::SmoothField, Some(rel), Some(digest)) => {
                // The host checks the digest and decodes one bounded snapshot.
                self.verify_host_source(project, root, page, &evidence, rel, digest)?;
            }
            (ColorMode::RegionFlat, None, None)
                if evidence.source_render_job_id.is_none()
                    && evidence.source_attempt_id.is_none() => {}
            _ => return Err(ColorizerError::DigestMismatch("original candidate".into())),
        }
        if timestamp(&evidence.authored_utc)? > time::OffsetDateTime::now_utc() {
            return Err(invalid("render evidence timestamp is in the future"));
        }
        Ok(evidence)
    }

    fn matches_layer_context(&self, page: &Page, job: &RenderJobRequest) -> bool {
        job.page_id == page.page_id
            && job.source_sha256 == page.canonical_sha256
            && Some(job.mask_rev) == page.mask_rev
            && job.palette_rev == self.layer_palette_rev
            && job.style_rev == self.style.revision
            && job.scene_rev == self.scene_rev
    }

    fn verify_host_source(
        &self,
        project: &Project,
        root: &WorkRoot,
        page: &Page,
        evidence: &RenderEvidence,
        rel: &RelativeWorkPath,
        digest: &Sha256Digest,
    ) -> ColorizerResult<()> {
        let (job, attempt_id) = match (&evidence.source_render_job_id, &evidence.source_attempt_id)
        {
            (Some(job_id), Some(attempt_id)) => {
                PageId::new(attempt_id)?;
                (source_job(root, job_id)?, attempt_id.clone())
            }
            (None, None) => self.legacy_host_source(root, page, rel, digest)?,
            _ => return Err(invalid("incomplete render job and attempt binding")),
        };
        if !self.matches_layer_context(page, &job)
            || job.mode != ColorMode::SmoothField
            || job.expected_role == ArtifactRole::PaletteSheet
            || !job.covers_page(page)
        {
            return Err(invalid(
                "host original is not bound to this full-page color layer",
            ));
        }
        // The current scoped palette digest was already matched to the saved render.
        // Unrelated palette edits may advance the project without changing this layer.
        let mut context = project.clone();
        context.color_bible_rev = Some(self.layer_palette_rev);
        let candidate = colorizer_host::verify_render_ingestion(root, &context, &job)?;
        if candidate.attempt_id != attempt_id
            || candidate.artifact.relpath != *rel
            || candidate.sha256 != *digest
        {
            return Err(ColorizerError::DigestMismatch(
                "render host original".into(),
            ));
        }
        Ok(())
    }

    fn legacy_host_source(
        &self,
        root: &WorkRoot,
        page: &Page,
        rel: &RelativeWorkPath,
        digest: &Sha256Digest,
    ) -> ColorizerResult<(RenderJobRequest, String)> {
        let mut matches = BTreeMap::new();
        for entry in std::fs::read_dir(path(root, "jobs")?)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name
                .to_str()
                .filter(|name| name.ends_with(".candidate.json"))
            else {
                continue;
            };
            let Ok(candidate) = json::<ValidatedCandidate>(&path(root, format!("jobs/{name}"))?)
            else {
                continue;
            };
            if candidate.artifact.relpath != *rel || candidate.sha256 != *digest {
                continue;
            }
            let job_id = &candidate.render_job_id;
            if name != format!("{job_id}.candidate.json")
                && name != format!("{job_id}.{}.candidate.json", candidate.attempt_id)
            {
                continue;
            }
            let Ok(job) = source_job(root, job_id) else {
                continue;
            };
            if self.matches_layer_context(page, &job) {
                // Count matching identities before role or reference validation so a
                // second receipt cannot hide stale or non-spatial original provenance.
                matches.insert((candidate.render_job_id, candidate.attempt_id), job);
            }
        }
        let mut unique = matches.into_iter();
        match (unique.next(), unique.next()) {
            (Some(((_, attempt_id), job)), None) => Ok((job, attempt_id)),
            _ => Err(invalid(
                "legacy render requires one unambiguous host original receipt; recompose the page",
            )),
        }
    }
}

fn source_job(root: &WorkRoot, job_id: &str) -> ColorizerResult<RenderJobRequest> {
    PageId::new(job_id)?;
    let job: RenderJobRequest = json(&path(root, format!("jobs/{job_id}.json"))?)?;
    job.validate()?;
    if job.render_job_id != job_id {
        return Err(invalid(
            "render job ID does not match its persisted request",
        ));
    }
    Ok(job)
}

fn context_file<T: serde::de::DeserializeOwned>(
    root: &WorkRoot,
    name: &str,
) -> ColorizerResult<(T, Sha256Digest)> {
    let bytes = files::read(&path(root, name)?, files::METADATA_LIMIT)?;
    Ok((
        serde_json::from_slice(&bytes)?,
        Sha256Digest::from_bytes(&bytes),
    ))
}

fn required_rev(value: Option<u64>, label: &str) -> ColorizerResult<u64> {
    value
        .filter(|&v| v != 0)
        .ok_or_else(|| ColorizerError::MissingArtifact(label.to_owned()))
}

pub(crate) fn valid_worker(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl RegionEvidence {
    fn validate(&self, page: &Page) -> ColorizerResult<()> {
        let mut labels = BTreeSet::new();
        for region in &self.regions {
            if region.label == 0
                || !labels.insert(region.label)
                || !bounds_valid(region.bounds, page.width, page.height)
            {
                return Err(invalid("invalid or duplicate region coordinates"));
            }
        }
        for &bounds in self.bubble_bounds.iter().chain(&self.text_bounds) {
            if !bounds_valid(bounds, page.width, page.height) {
                return Err(invalid("invalid detector coordinates"));
            }
        }
        if self
            .findings
            .iter()
            .any(|finding| finding.page_id != page.page_id)
        {
            return Err(invalid("detector finding belongs to another page"));
        }
        Ok(())
    }

    pub(crate) fn colors(
        &self,
        lighting: Option<&SceneLightingOverride>,
    ) -> BTreeMap<u16, colorcore_rs::RegionColor> {
        self.regions
            .iter()
            .filter(|region| region.resolved)
            .filter_map(|region| {
                region
                    .srgb
                    .map(|srgb| (region.label, scene_region_color(srgb, lighting)))
            })
            .collect()
    }
}

pub fn scene_region_color(
    srgb: [u8; 3],
    lighting: Option<&SceneLightingOverride>,
) -> colorcore_rs::RegionColor {
    let color = colorcore_rs::RegionColor::from_srgb(srgb);
    match lighting {
        Some(lighting) => color.with_scene_lighting(
            lighting.tint_srgb,
            lighting.temperature_bias,
            lighting.saturation_multiplier,
        ),
        None => color,
    }
}

pub(crate) fn bounds_valid([x, y, w, h]: [u32; 4], width: u32, height: u32) -> bool {
    w != 0
        && h != 0
        && x.checked_add(w).is_some_and(|right| right <= width)
        && y.checked_add(h).is_some_and(|bottom| bottom <= height)
}
