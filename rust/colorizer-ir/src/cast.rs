//! Six-view reference evidence and human decisions for an imported source.
//!
//! Adapted from Numera Comic Builder, copyright Kiaro Sama, GPL-3.0-or-later.
//! Revision e6c9a2353d646b9657d36f1b0e489bc04a74326d, builder-host cast_types.rs,
//! reference_plan.rs, cast.rs and human_review.rs. This version uses measured
//! pixel rectangles, color sheets and the Colorizer workspace transaction.

use crate::{
    ColorizerError, ColorizerResult, Project, ProjectStatus, RelativeWorkPath, SCHEMA_VERSION,
    Sha256Digest, WorkRoot, WorkspaceLock, commit_project_with_lock, document, journal,
    verify_originals_immutable, with_artifact_transaction,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
};

mod approval;
mod model;

pub use approval::ApprovedCast;
use model::PacketBody;
pub use model::{
    Appearance, ApprovalPacket, Decision, HumanReceipt, Image, PlanInput, PlannedView, Raster,
    RecordedDecision, ReferencePlan, RegisteredSheet, RightsBasis, Roster, Sheet, Source, Status,
    View, ViewName,
};

const REGISTRY: &str = "references/cast/registry.json";
const MAX_SOURCES: usize = 64;
const MAX_APPEARANCES: usize = 256;
const MAX_DECISIONS: usize = 512;
const MAX_REGISTRY_BYTES: usize = 16 << 20;

const VIEWS: [ViewName; 6] = [
    ViewName::FaceFront,
    ViewName::FaceThreeQuarter,
    ViewName::FaceProfile,
    ViewName::BodyFront,
    ViewName::BodySide,
    ViewName::BodyBack,
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    roster: Roster,
    source_sha256: Sha256Digest,
    scope_revision: u64,
    review_round: u64,
    sheets: Vec<RegisteredSheet>,
    decisions: Vec<RecordedDecision>,
    current_decision: Option<usize>,
}

fn invalid(message: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(message.into())
}

fn text(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 8192 && !value.contains('\0')
}

fn digest(value: &impl Serialize) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(value)?))
}

fn verify_views(views: &[View], [width, height]: [u32; 2]) -> ColorizerResult<()> {
    if views.len() > VIEWS.len() {
        return Err(invalid("at most six named views fit a reference image"));
    }
    let mut names = BTreeSet::new();
    let mut rectangles = BTreeSet::new();
    for view in views {
        let [x, y, w, h] = view.rect;
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|end| end > width)
            || y.checked_add(h).is_none_or(|end| end > height)
        {
            return Err(invalid(
                "cast view rectangle is empty or outside its raster",
            ));
        }
        if !names.insert(view.view) || !rectangles.insert(view.rect) {
            return Err(ColorizerError::DuplicateKey(
                "cast view or measured crop".into(),
            ));
        }
    }
    Ok(())
}

fn verify_sources(
    sources: &[Source],
    rasters: &[Raster],
) -> ColorizerResult<BTreeMap<ViewName, (usize, [u32; 4])>> {
    if !(1..=MAX_SOURCES).contains(&sources.len()) || sources.len() != rasters.len() {
        return Err(invalid(
            "cast evidence needs one to 64 verified source images",
        ));
    }
    let mut selected = BTreeMap::new();
    let mut digests = BTreeSet::new();
    for (index, (source, raster)) in sources.iter().zip(rasters).enumerate() {
        if !text(&source.locator) || !text(&source.rights) {
            return Err(invalid("source locator and rights statement are required"));
        }
        if !digests.insert(&source.sha256) {
            return Err(ColorizerError::DuplicateKey(
                "cast evidence source digest".into(),
            ));
        }
        if Sha256Digest::from_bytes(&raster.bytes) != source.sha256 {
            return Err(ColorizerError::DigestMismatch(source.path.to_string()));
        }
        verify_views(&source.views, raster.dimensions)?;
        for view in &source.views {
            selected.entry(view.view).or_insert((index, view.rect));
        }
    }
    Ok(selected)
}

/// Select the first verified source crop that shows each named view.
pub fn reference_plan(input: PlanInput, rasters: &[Raster]) -> ColorizerResult<ReferencePlan> {
    document::check_schema(input.schema_version)?;
    Appearance::new(&input.character_id, &input.state_id).validate()?;
    let selected = verify_sources(&input.sources, rasters)?;
    let missing_views: Vec<_> = VIEWS
        .into_iter()
        .filter(|v| !selected.contains_key(v))
        .collect();
    let views = VIEWS
        .into_iter()
        .map(|view| {
            let source = selected.get(&view);
            PlannedView {
                view,
                source_index: source.map(|(index, _)| *index),
                rect: source.map(|(_, rect)| *rect),
            }
        })
        .collect();
    Ok(ReferencePlan {
        schema_version: SCHEMA_VERSION,
        character_id: input.character_id,
        state_id: input.state_id,
        mode: if missing_views.is_empty() {
            "reuse_complete"
        } else {
            "complete_missing"
        },
        views,
        missing_views,
        sources: input.sources,
    })
}

fn original_source_digest(project: &Project) -> ColorizerResult<Sha256Digest> {
    let pages: Vec<_> = project
        .pages
        .iter()
        .map(|p| {
            (
                &p.page_id,
                &p.original_sha256,
                &p.canonical_sha256,
                p.width,
                p.height,
                p.bit_depth,
                p.has_alpha,
            )
        })
        .collect();
    digest(&(&project.project_id, &project.reading_direction, pages))
}

fn verify_source_bytes(root: &WorkRoot, project: &Project) -> ColorizerResult<()> {
    verify_originals_immutable(root, project)?;
    for page in &project.pages {
        verify_asset(root, &page.canonical_relpath, &page.canonical_sha256)?;
    }
    Ok(())
}

fn read_registry(root: &WorkRoot, project: &Project) -> ColorizerResult<Option<Registry>> {
    let path = root.named(REGISTRY)?;
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !project.cast_scope_active => {
            return Ok(None);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(ColorizerError::MissingArtifact(
                "managed cast registry".into(),
            ));
        }
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_REGISTRY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REGISTRY_BYTES {
        return Err(ColorizerError::BudgetExhausted(
            "cast registry bytes".into(),
        ));
    }
    let registry: Registry = serde_json::from_slice(&bytes)?;
    let mut normalized = registry.roster.clone();
    normalized.normalize()?;
    if !project.cast_scope_active
        || registry.source_sha256 != original_source_digest(project)?
        || normalized != registry.roster
    {
        return Err(ColorizerError::DigestMismatch(
            "cast roster or source".into(),
        ));
    }
    if let Some(index) = registry.current_decision {
        let decision = registry
            .decisions
            .get(index)
            .ok_or_else(|| invalid("invalid current cast decision index"))?;
        validate_receipt(&decision.receipt)?;
    }
    Ok(Some(registry))
}

fn managed_registry(root: &WorkRoot, project: &Project) -> ColorizerResult<Registry> {
    read_registry(root, project)?
        .ok_or_else(|| ColorizerError::MissingArtifact("cast roster; run cast scope".into()))
}

type NewAssets<'a> = BTreeMap<RelativeWorkPath, &'a [u8]>;

fn save(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    mut project: Project,
    registry: &Registry,
    invalidate: bool,
    new_assets: NewAssets<'_>,
) -> ColorizerResult<Project> {
    let bytes = serde_json::to_vec(registry)?;
    if bytes.len() > MAX_REGISTRY_BYTES {
        return Err(ColorizerError::BudgetExhausted(
            "cast registry bytes".into(),
        ));
    }
    let path = RelativeWorkPath::new(REGISTRY)?;
    let target = root.resolve(&path)?;
    let paths = std::iter::once(path)
        .chain(new_assets.keys().cloned())
        .collect::<Vec<_>>();
    with_artifact_transaction(root, lock, &paths, || {
        for (path, data) in new_assets {
            journal::atomic_write(&root.resolve(&path)?, data)?;
        }
        journal::atomic_write(&target, &bytes)?;
        let activate = !project.cast_scope_active;
        project.cast_scope_active = true;
        let invalidate = invalidate && project.pages.iter().any(|page| page.rendered_rev.is_some());
        if invalidate {
            for page in &mut project.pages {
                page.invalidate_color();
            }
            if project.status == ProjectStatus::Completed {
                project.status = ProjectStatus::ReviewRequired;
            }
        }
        if activate || invalidate {
            commit_project_with_lock(root, &project, lock)
        } else {
            Ok(project)
        }
    })
}

pub fn set_scope(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    mut roster: Roster,
) -> ColorizerResult<Project> {
    root.validate_lock(lock)?;
    roster.normalize()?;
    let registry = match read_registry(root, project)? {
        Some(registry) if registry.roster == roster => return Ok(project.clone()),
        Some(mut registry) => {
            registry.roster = roster;
            registry.scope_revision = increment(registry.scope_revision)?;
            registry.current_decision = None;
            registry
        }
        None => Registry {
            roster,
            source_sha256: original_source_digest(project)?,
            scope_revision: 1,
            review_round: 1,
            sheets: vec![],
            decisions: vec![],
            current_decision: None,
        },
    };
    fs::create_dir_all(root.named("references/cast")?)?;
    save(
        root,
        lock,
        project.clone(),
        &registry,
        true,
        BTreeMap::new(),
    )
}

fn increment(n: u64) -> ColorizerResult<u64> {
    n.checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("cast revisions".into()))
}

fn verify_asset(
    root: &WorkRoot,
    path: &RelativeWorkPath,
    expected: &Sha256Digest,
) -> ColorizerResult<()> {
    let file = root.resolve(path)?;
    if !file.metadata()?.is_file() {
        return Err(ColorizerError::InvalidPath(path.to_string()));
    }
    if Sha256Digest::from_bounded_file(file, crate::Page::MAX_INPUT_BYTES)? != *expected {
        return Err(ColorizerError::DigestMismatch(path.to_string()));
    }
    Ok(())
}

fn asset_path(hash: &Sha256Digest, extension: &str) -> ColorizerResult<RelativeWorkPath> {
    if !matches!(extension, "png" | "jpg" | "tiff" | "webp") {
        return Err(invalid("unsupported cast image format"));
    }
    RelativeWorkPath::new(format!("references/cast/{hash}.{extension}"))
}

fn collect_new_asset<'a>(
    root: &WorkRoot,
    assets: &mut NewAssets<'a>,
    path: &RelativeWorkPath,
    expected: &Sha256Digest,
    bytes: &'a [u8],
) -> ColorizerResult<()> {
    let target = root.resolve(path)?;
    if target.try_exists()? {
        verify_asset(root, path, expected)
    } else {
        assets.entry(path.clone()).or_insert(bytes);
        Ok(())
    }
}

/// Persist exact source and sheet bytes, then publish their immutable revision together.
pub fn register(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    mut sheet: Sheet,
    image: Raster,
    sources: &[Raster],
) -> ColorizerResult<RegisteredSheet> {
    root.validate_lock(lock)?;
    document::check_schema(sheet.schema_version)?;
    let appearance = Appearance::new(&sheet.character_id, &sheet.state_id);
    appearance.validate()?;
    if sheet.revision == 0 || !text(&sheet.identity) || !text(&sheet.era) {
        return Err(invalid(
            "cast revision, identity and story era are required",
        ));
    }
    let mut registry = managed_registry(root, project)?;
    if registry
        .roster
        .appearances
        .binary_search(&appearance)
        .is_err()
    {
        return Err(invalid("cast appearance is outside the current roster"));
    }
    if image.extension != "png" || Sha256Digest::from_bytes(&image.bytes) != sheet.image.sha256 {
        return Err(ColorizerError::DigestMismatch("cast PNG or format".into()));
    }
    if sheet.views.len() != VIEWS.len() {
        return Err(invalid("provide all six named cast sheet views"));
    }
    verify_views(&sheet.views, image.dimensions)?;
    sheet.views.sort_unstable_by_key(|v| v.view);
    let covered = verify_sources(&sheet.sources, sources)?;
    sheet.reconstructed_views.sort_unstable();
    if sheet
        .reconstructed_views
        .windows(2)
        .any(|pair| pair[0] == pair[1])
    {
        return Err(ColorizerError::DuplicateKey(
            "reconstructed cast view".into(),
        ));
    }
    if VIEWS
        .iter()
        .any(|v| !covered.contains_key(v) && !sheet.reconstructed_views.contains(v))
    {
        return Err(invalid(
            "label every view missing from source evidence as reconstructed",
        ));
    }
    if sheet
        .achromatic_reason
        .as_deref()
        .is_some_and(|reason| !text(reason))
    {
        return Err(invalid(
            "an achromatic reason must explain the neutral color design",
        ));
    }
    for (source, raster) in sheet.sources.iter_mut().zip(sources) {
        source.path = asset_path(&source.sha256, raster.extension)?;
        source.views.sort_unstable_by_key(|v| v.view);
    }
    sheet.image.path = asset_path(&sheet.image.sha256, image.extension)?;
    let [width, height] = image.dimensions;
    let entry = RegisteredSheet {
        sheet_sha256: digest(&(&sheet, width, height))?,
        sheet,
        width,
        height,
    };
    let existing = registry.sheets.iter().position(|old| {
        old.sheet.character_id == appearance.character_id
            && old.sheet.state_id == appearance.state_id
    });
    if let Some(old) = existing.map(|index| &registry.sheets[index])
        && old != &entry
        && old.sheet.revision >= entry.sheet.revision
    {
        return Err(ColorizerError::Conflict(
            "cast revision must increase when a sheet changes".into(),
        ));
    }
    let mut assets = BTreeMap::new();
    collect_new_asset(
        root,
        &mut assets,
        &entry.sheet.image.path,
        &entry.sheet.image.sha256,
        &image.bytes,
    )?;
    for (source, raster) in entry.sheet.sources.iter().zip(sources) {
        collect_new_asset(
            root,
            &mut assets,
            &source.path,
            &source.sha256,
            &raster.bytes,
        )?;
    }
    if let Some(index) = existing {
        if registry.sheets[index] == entry {
            if !assets.is_empty() {
                save(root, lock, project.clone(), &registry, false, assets)?;
            }
            return Ok(entry);
        }
        registry.sheets[index] = entry.clone();
    } else {
        registry.sheets.push(entry.clone());
    }
    registry.current_decision = None;
    save(root, lock, project.clone(), &registry, true, assets)?;
    Ok(entry)
}

impl Registry {
    fn selected(&self, appearance: &Appearance) -> Option<&RegisteredSheet> {
        self.sheets.iter().find(|row| {
            row.sheet.character_id == appearance.character_id
                && row.sheet.state_id == appearance.state_id
        })
    }

    fn current(&self) -> Option<&RecordedDecision> {
        self.current_decision
            .and_then(|index| self.decisions.get(index))
    }

    fn packet(&self, root: &WorkRoot, project: &Project) -> ColorizerResult<ApprovalPacket> {
        let mut sheets = Vec::with_capacity(self.roster.appearances.len());
        let mut verified = BTreeSet::new();
        for appearance in &self.roster.appearances {
            let row = self.selected(appearance).ok_or_else(|| {
                ColorizerError::MissingArtifact(format!(
                    "cast sheet for {}:{}",
                    appearance.character_id, appearance.state_id
                ))
            })?;
            if digest(&(&row.sheet, row.width, row.height))? != row.sheet_sha256 {
                return Err(ColorizerError::DigestMismatch("cast sheet metadata".into()));
            }
            for (path, hash) in std::iter::once((&row.sheet.image.path, &row.sheet.image.sha256))
                .chain(
                    row.sheet
                        .sources
                        .iter()
                        .map(|source| (&source.path, &source.sha256)),
                )
            {
                if verified.insert((path, hash)) {
                    verify_asset(root, path, hash)?;
                }
            }
            sheets.push(row.clone());
        }
        let body = PacketBody {
            schema_version: SCHEMA_VERSION,
            project_id: project.project_id.clone(),
            source_sha256: self.source_sha256.clone(),
            scope_revision: self.scope_revision,
            review_round: self.review_round,
            appearances: self.roster.appearances.clone(),
            non_cast_props: self.roster.non_cast_props.clone(),
            sheets,
        };
        Ok(ApprovalPacket {
            packet_sha256: digest(&body)?,
            body,
        })
    }
}

pub fn approval_packet(root: &WorkRoot, project: &Project) -> ColorizerResult<ApprovalPacket> {
    let registry = managed_registry(root, project)?;
    verify_source_bytes(root, project)?;
    registry.packet(root, project)
}

fn validate_receipt(receipt: &HumanReceipt) -> ColorizerResult<()> {
    document::check_schema(receipt.schema_version)?;
    if !text(&receipt.human_id) || !text(&receipt.evidence) {
        return Err(invalid(
            "record the human's identity and explicit response evidence",
        ));
    }
    Ok(())
}

pub fn record_decision(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &Project,
    receipt: HumanReceipt,
) -> ColorizerResult<RecordedDecision> {
    root.validate_lock(lock)?;
    validate_receipt(&receipt)?;
    let mut registry = managed_registry(root, project)?;
    verify_source_bytes(root, project)?;
    let packet = registry.packet(root, project)?;
    if let Some(current) = registry.current()
        && current.receipt == receipt
    {
        return Ok(current.clone());
    }
    if receipt.packet_sha256 != packet.packet_sha256 {
        return Err(ColorizerError::Conflict(
            "stale cast approval packet; show the current packet before recording a decision"
                .into(),
        ));
    }
    if registry.decisions.len() >= MAX_DECISIONS {
        return Err(ColorizerError::BudgetExhausted("cast decisions".into()));
    }
    let rejects = receipt.decision == Decision::Reject;
    if rejects {
        // A later approval must address a new packet even if the sheets did not change.
        registry.review_round = increment(registry.review_round)?;
    }
    let recorded = RecordedDecision {
        receipt,
        recorded_utc: document::now()?,
    };
    registry.current_decision = Some(registry.decisions.len());
    registry.decisions.push(recorded.clone());
    save(
        root,
        lock,
        project.clone(),
        &registry,
        rejects,
        BTreeMap::new(),
    )?;
    Ok(recorded)
}

pub fn status(root: &WorkRoot, project: &Project) -> ColorizerResult<Status> {
    let Some(registry) = read_registry(root, project)? else {
        return Ok(Status {
            status: "legacy",
            missing_appearances: vec![],
            packet_sha256: None,
        });
    };
    let missing_appearances: Vec<_> = registry
        .roster
        .appearances
        .iter()
        .filter(|appearance| registry.selected(appearance).is_none())
        .cloned()
        .collect();
    let packet_sha256 = if missing_appearances.is_empty() {
        verify_source_bytes(root, project)?;
        Some(registry.packet(root, project)?.packet_sha256)
    } else {
        None
    };
    let status = match registry.current() {
        Some(decision) if decision.receipt.decision == Decision::Reject => "rejected",
        Some(decision) if Some(&decision.receipt.packet_sha256) == packet_sha256.as_ref() => {
            "accepted"
        }
        _ => "pending",
    };
    Ok(Status {
        status,
        missing_appearances,
        packet_sha256,
    })
}

/// Require a current human decision while the caller holds the project lock.
/// Legacy workspaces have no registry and return no packet binding.
pub fn require_approval(
    root: &WorkRoot,
    project: &Project,
) -> ColorizerResult<Option<Sha256Digest>> {
    Ok(approved_cast(root, project)?.map(|cast| cast.0.packet_sha256))
}

/// Read the current human-approved appearances while holding the project lock.
pub fn approved_cast(root: &WorkRoot, project: &Project) -> ColorizerResult<Option<ApprovedCast>> {
    verified_approval(root, project, true)
}

/// Read approval for one existing job whose caller checks that job's canonical source.
pub fn approved_cast_for_job(
    root: &WorkRoot,
    project: &Project,
) -> ColorizerResult<Option<ApprovedCast>> {
    verified_approval(root, project, false)
}

fn verified_approval(
    root: &WorkRoot,
    project: &Project,
    verify_canonical: bool,
) -> ColorizerResult<Option<ApprovedCast>> {
    let Some(registry) = read_registry(root, project)? else {
        return Ok(None);
    };
    let accepted = registry
        .current()
        .filter(|row| row.receipt.decision == Decision::Accept)
        .ok_or_else(|| {
            ColorizerError::Conflict(
                "human cast approval is pending or rejected; run cast status".into(),
            )
        })?;
    if verify_canonical {
        verify_source_bytes(root, project)?;
    }
    let packet = registry.packet(root, project)?;
    if packet.packet_sha256 != accepted.receipt.packet_sha256 {
        return Err(ColorizerError::DigestMismatch(
            "current cast approval packet".into(),
        ));
    }
    Ok(Some(ApprovedCast(packet)))
}
