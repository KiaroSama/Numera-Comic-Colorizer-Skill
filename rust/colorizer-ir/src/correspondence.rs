//! Source-bound packets for an agent to propose, or explicitly decline, character matches.
use crate::{ColorizerError, ColorizerResult, PageId, RelativeWorkPath, Sha256Digest, document};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const CORRESPONDENCE_TARGET_LIMIT: usize = 256;
pub const CORRESPONDENCE_REFERENCE_LIMIT: usize = 64;
pub type CorrespondenceRect = [u32; 4];

fn invalid(message: &str) -> ColorizerError {
    ColorizerError::Validation(message.to_owned())
}

fn rect_fits([x, y, w, h]: CorrespondenceRect, [width, height]: [u32; 2]) -> bool {
    w > 0
        && h > 0
        && x.checked_add(w).is_some_and(|v| v <= width)
        && y.checked_add(h).is_some_and(|v| v <= height)
}

fn contains_point([x, y, w, h]: CorrespondenceRect, [px, py]: [u32; 2]) -> bool {
    px.checked_sub(x).is_some_and(|v| v < w) && py.checked_sub(y).is_some_and(|v| v < h)
}

fn note(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 1024
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceSources {
    pub schema_version: u32,
    pub sources: Vec<CorrespondenceSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceSource {
    pub reference_id: PageId,
    pub character_id: PageId,
    pub state_id: PageId,
    pub path: RelativeWorkPath,
    pub sha256: Sha256Digest,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<SourcePart>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcePart {
    pub part: PageId,
    pub crop: Option<CorrespondenceRect>,
}

impl CorrespondenceSources {
    pub fn validate(&self) -> ColorizerResult<()> {
        document::check_schema(self.schema_version)?;
        validate_sources(&self.sources.iter().collect::<Vec<_>>())
    }
}

fn validate_sources(sources: &[&CorrespondenceSource]) -> ColorizerResult<()> {
    if !(1..=CORRESPONDENCE_REFERENCE_LIMIT).contains(&sources.len()) {
        return Err(invalid(
            "supply 1..64 references per catalog; split larger source sets into explicit catalogs",
        ));
    }
    let mut ids = BTreeSet::new();
    let mut identities = BTreeSet::new();
    for src in sources {
        if !ids.insert(&src.reference_id)
            || !identities.insert((&src.character_id, &src.state_id, &src.sha256))
        {
            return Err(invalid("duplicate reference identity for this appearance"));
        }
        if src.parts.len() > 64
            || src
                .parts
                .iter()
                .any(|part| part.crop.is_some_and(|r| !rect_fits(r, [u32::MAX; 2])))
        {
            return Err(invalid("invalid source part suggestions"));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceAsset {
    pub path: RelativeWorkPath,
    pub sha256: Sha256Digest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PacketReference {
    pub source: CorrespondenceSource,
    /// Full, EXIF-oriented PNG in the packet. Its coordinates are the material sampler coordinates.
    pub oriented: CorrespondenceAsset,
    pub dimensions: [u32; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_views: Vec<CorrespondenceRect>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceRegion {
    pub label: u16,
    pub bounds: CorrespondenceRect,
    pub interior: [u32; 2],
    pub membership_sha256: Sha256Digest,
    pub overlay_rgb: [u8; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<DetailCrop>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailCrop {
    pub asset: CorrespondenceAsset,
    /// Native-size crop of the canonical page. Add its origin to convert local to page coordinates.
    pub page_rect: CorrespondenceRect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondencePage {
    pub page_id: PageId,
    pub dimensions: [u32; 2],
    pub canonical: CorrespondenceAsset,
    pub mask_rev: u64,
    pub mask_sha256: Sha256Digest,
    pub region_evidence_sha256: Sha256Digest,
    pub labels: CorrespondenceAsset,
    pub overlay: CorrespondenceAsset,
    pub regions: Vec<CorrespondenceRegion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceRequest {
    pub schema_version: u32,
    pub request_id: Sha256Digest,
    pub project_id: PageId,
    pub batch: usize,
    pub batch_count: usize,
    pub batch_size: usize,
    pub cast_packet_sha256: Option<Sha256Digest>,
    pub palette_revision: Option<u64>,
    pub palette_sha256: Option<Sha256Digest>,
    pub palette_proposal_sha256: Option<Sha256Digest>,
    pub references: Vec<PacketReference>,
    pub pages: Vec<CorrespondencePage>,
}

impl CorrespondenceRequest {
    /// Bind the directory name to every authority and asset. The exchange digest additionally
    /// authenticates the exact persisted bytes, including their formatting and the directory ID.
    pub fn identity(&self) -> ColorizerResult<Sha256Digest> {
        Ok(Sha256Digest::from_bytes(&serde_json::to_vec(&(
            self.schema_version,
            &self.project_id,
            self.batch,
            self.batch_count,
            self.batch_size,
            &self.cast_packet_sha256,
            self.palette_revision,
            &self.palette_sha256,
            &self.palette_proposal_sha256,
            &self.references,
            &self.pages,
        ))?))
    }

    pub fn validate(&self) -> ColorizerResult<()> {
        document::check_schema(self.schema_version)?;
        if self.request_id != self.identity()?
            || self.batch == 0
            || self.batch > self.batch_count
            || !(1..=CORRESPONDENCE_TARGET_LIMIT).contains(&self.batch_size)
            || self.palette_revision.is_some() != self.palette_sha256.is_some()
            || self.pages.is_empty()
            || self.pages.len() > 64
        {
            return Err(invalid(
                "invalid correspondence request identity, page count or batch",
            ));
        }
        validate_sources(
            &self
                .references
                .iter()
                .map(|r| &r.source)
                .collect::<Vec<_>>(),
        )?;
        for reference in &self.references {
            if reference.dimensions.contains(&0)
                || reference
                    .source
                    .parts
                    .iter()
                    .filter_map(|p| p.crop)
                    .chain(reference.approved_views.iter().copied())
                    .any(|r| !rect_fits(r, reference.dimensions))
            {
                return Err(invalid("reference crop outside oriented image"));
            }
        }
        let mut pages = BTreeSet::new();
        let mut count = 0;
        for page in &self.pages {
            if !pages.insert(&page.page_id) || page.dimensions.contains(&0) {
                return Err(invalid("invalid correspondence page"));
            }
            let mut labels = BTreeSet::new();
            for region in &page.regions {
                if region.label == 0
                    || !labels.insert(region.label)
                    || !rect_fits(region.bounds, page.dimensions)
                    || !contains_point(region.bounds, region.interior)
                    || region.detail.as_ref().is_some_and(|d| {
                        !rect_fits(d.page_rect, page.dimensions)
                            || !contains_point(d.page_rect, region.interior)
                    })
                {
                    return Err(invalid("invalid correspondence region"));
                }
            }
            count += page.regions.len();
        }
        if !(1..=self.batch_size).contains(&count) {
            return Err(invalid("expected 1..256 editable labels per packet"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrespondenceDecision {
    Proposed,
    Unresolved,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceCrop {
    pub reference_id: PageId,
    pub crop: CorrespondenceRect,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceAssignment {
    pub decision: CorrespondenceDecision,
    pub page_id: PageId,
    pub label: u16,
    pub character_id: PageId,
    pub state_id: PageId,
    pub part: PageId,
    pub references: Vec<ReferenceCrop>,
    pub page_point: [u32; 2],
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnresolvedItem {
    pub page_id: PageId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character_id: Option<PageId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_id: Option<PageId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<PageId>,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrespondenceResult {
    pub schema_version: u32,
    pub request_id: Sha256Digest,
    pub request_sha256: Sha256Digest,
    pub assignments: Vec<CorrespondenceAssignment>,
    pub unresolved: Vec<UnresolvedItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
}

impl CorrespondenceResult {
    pub fn validate_against(&self, request: &CorrespondenceRequest) -> ColorizerResult<()> {
        document::check_schema(self.schema_version)?;
        request.validate()?;
        if self.request_id != request.request_id
            || self.request_sha256 != Sha256Digest::from_bytes(&serde_json::to_vec_pretty(request)?)
            || self.assignments.len() > CORRESPONDENCE_TARGET_LIMIT
            || self.unresolved.len() > CORRESPONDENCE_TARGET_LIMIT
            || self.provenance.as_deref().is_some_and(|s| !note(s))
        {
            return Err(invalid("invalid result identity, count or provenance"));
        }
        let mut selected = BTreeSet::new();
        let mut select = |id: &PageId, label: u16| -> ColorizerResult<&CorrespondenceRegion> {
            let region = request
                .pages
                .iter()
                .find(|page| page.page_id == *id)
                .and_then(|p| p.regions.iter().find(|r| r.label == label))
                .ok_or_else(|| invalid("label is outside this packet's editable selection"))?;
            if !selected.insert((id.clone(), label)) {
                return Err(invalid(
                    "contradictory or duplicate ownership of one label; refine mixed regions and prepare a fresh packet",
                ));
            }
            Ok(region)
        };
        let appearance = |c: &PageId, s: &PageId| {
            request
                .references
                .iter()
                .any(|r| r.source.character_id == *c && r.source.state_id == *s)
        };
        for a in &self.assignments {
            let region = select(&a.page_id, a.label)?;
            if !appearance(&a.character_id, &a.state_id)
                || !contains_point(region.bounds, a.page_point)
                || !note(&a.reason)
                || a.confidence
                    .is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
                || a.references.len() > CORRESPONDENCE_REFERENCE_LIMIT
                || (a.decision == CorrespondenceDecision::Proposed && a.references.is_empty())
            {
                return Err(invalid(
                    "invalid assignment identity, page evidence, reference count or diagnostic",
                ));
            }
            let mut seen = BTreeSet::new();
            for crop in &a.references {
                let r = request
                    .references
                    .iter()
                    .find(|r| {
                        r.source.reference_id == crop.reference_id
                            && r.source.character_id == a.character_id
                            && r.source.state_id == a.state_id
                    })
                    .ok_or_else(|| {
                        invalid("reference is not authorized for this character and state")
                    })?;
                let [x, y, w, h] = crop.crop;
                if !seen.insert(crop)
                    || !rect_fits(crop.crop, r.dimensions)
                    || u64::from(w) * u64::from(h) > 2 * 1024 * 1024
                    || (!r.approved_views.is_empty()
                        && !r.approved_views.iter().any(|rect| {
                            contains_point(*rect, [x, y])
                                && contains_point(*rect, [x + (w - 1), y + (h - 1)])
                        }))
                {
                    return Err(invalid(
                        "duplicate or invalid measured crop, or outside approved views",
                    ));
                }
            }
        }
        for u in &self.unresolved {
            if !note(&u.reason)
                || !request.pages.iter().any(|p| p.page_id == u.page_id)
                || match (&u.character_id, &u.state_id) {
                    (Some(c), Some(s)) => !appearance(c, s),
                    (None, None) => u.part.is_some() || u.label.is_none(),
                    _ => true,
                }
            {
                return Err(invalid("invalid unresolved location, appearance or reason"));
            }
            if let Some(label) = u.label {
                select(&u.page_id, label)?;
            }
        }
        if selected.len() != request.pages.iter().map(|p| p.regions.len()).sum::<usize>() {
            return Err(invalid(
                "every packet label needs a proposed match or an unresolved reason",
            ));
        }
        Ok(())
    }
}
