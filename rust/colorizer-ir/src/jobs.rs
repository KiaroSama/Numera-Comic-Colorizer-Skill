use crate::{ColorizerError, ColorizerResult, PageId, RegionId, RelativeWorkPath, Sha256Digest};
use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_IMAGE_ATTEMPTS: u32 = 3;
pub const DEFAULT_MAX_REPAIR_ROUNDS: u32 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySupport {
    Supported,
    Unsupported,
    Unknown,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HostCapabilities {
    #[serde(default = "crate::document::default_schema_version")]
    pub schema_version: u32,
    pub tool_identity: String,
    #[serde(default)]
    pub model_identity: Option<String>,
    pub observed_utc: String,
    pub schema_evidence: String,
    pub source_edit: CapabilitySupport,
    #[serde(default)]
    pub max_references: Option<u32>,
    pub native_mask: CapabilitySupport,
    pub output_size_control: CapabilitySupport,
    pub original_retrieval: CapabilitySupport,
    pub seed_control: CapabilitySupport,
    pub async_jobs: CapabilitySupport,
}
impl HostCapabilities {
    pub fn validate(&self) -> ColorizerResult<()> {
        crate::document::check_schema(self.schema_version)?;
        if self.tool_identity.trim().is_empty()
            || self.schema_evidence.trim().is_empty()
            || self
                .model_identity
                .as_ref()
                .is_some_and(|model| model.trim().is_empty())
        {
            return Err(ColorizerError::Validation(
                "host tool, supplied model and schema evidence must have nonblank identities or descriptions".into(),
            ));
        }
        if !self.observed_utc.ends_with('Z')
            || time::OffsetDateTime::parse(
                &self.observed_utc,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
        {
            return Err(ColorizerError::Validation(
                "host observation time must be an RFC 3339 UTC timestamp ending in Z".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    #[default]
    RegionFlat,
    SmoothField,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactRole {
    ColorProposal,
    PaletteSheet,
    ColorLayer,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransformKind {
    Identity,
    UniformScalePad,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoordinateTransform {
    pub kind: TransformKind,
    pub src_width: u32,
    pub src_height: u32,
    pub dst_width: u32,
    pub dst_height: u32,
    pub pad_left: u32,
    pub pad_top: u32,
    pub scale_x: f32,
    pub scale_y: f32,
}
impl CoordinateTransform {
    pub fn validate(&self) -> ColorizerResult<()> {
        let (sx, sy) = (f64::from(self.scale_x), f64::from(self.scale_y));
        let (lo, hi) = (sx.min(sy), sx.max(sy));
        let w = f64::from(self.src_width) * sx;
        let h = f64::from(self.src_height) * sy;
        if self.src_width == 0
            || self.src_height == 0
            || self.dst_width == 0
            || self.dst_height == 0
            || !sx.is_finite()
            || !sy.is_finite()
            || sx <= 0.0
            || sy <= 0.0
            || hi / lo > 1.01
            || w + 0.001 < 1.0
            || h + 0.001 < 1.0
            || w + f64::from(self.pad_left) > f64::from(self.dst_width) + 0.001
            || h + f64::from(self.pad_top) > f64::from(self.dst_height) + 0.001
            || self.kind == TransformKind::Identity
                && (self.src_width != self.dst_width
                    || self.src_height != self.dst_height
                    || self.pad_left != 0
                    || self.pad_top != 0
                    || self.scale_x != 1.0
                    || self.scale_y != 1.0)
        {
            return Err(ColorizerError::Validation(
                "invalid coordinate transform".into(),
            ));
        }
        Ok(())
    }

    pub fn uniform_scale_pad(
        src_width: u32,
        src_height: u32,
        dst_width: u32,
        dst_height: u32,
    ) -> ColorizerResult<Self> {
        if [src_width, src_height, dst_width, dst_height].contains(&0) {
            return Err(ColorizerError::Validation(
                "coordinate transform dimensions must be positive".into(),
            ));
        }
        let sx = f64::from(dst_width) / f64::from(src_width);
        let sy = f64::from(dst_height) / f64::from(src_height);
        let mut transform = Self {
            kind: if (src_width, src_height) == (dst_width, dst_height) {
                TransformKind::Identity
            } else {
                TransformKind::UniformScalePad
            },
            src_width,
            src_height,
            dst_width,
            dst_height,
            pad_left: 0,
            pad_top: 0,
            scale_x: sx as f32,
            scale_y: sy as f32,
        };
        let scale = sx.min(sy);
        if sx.max(sy) / scale > 1.01
            || f64::from(transform.scale_x.max(transform.scale_y))
                / f64::from(transform.scale_x.min(transform.scale_y))
                > 1.01
            || transform.validate().is_err()
        {
            let mut rounded = scale as f32;
            if f64::from(rounded) > scale
                && (f64::from(src_width) * f64::from(rounded) > f64::from(dst_width) + 0.001
                    || f64::from(src_height) * f64::from(rounded) > f64::from(dst_height) + 0.001)
            {
                rounded = rounded.next_down();
            }
            let padding = |src, dst| {
                ((f64::from(dst) - f64::from(src) * f64::from(rounded)).max(0.0) / 2.0).floor()
                    as u32
            };
            transform.pad_left = padding(src_width, dst_width);
            transform.pad_top = padding(src_height, dst_height);
            transform.scale_x = rounded;
            transform.scale_y = rounded;
        }
        transform.validate()?;
        Ok(transform)
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JobReferenceInput {
    pub ref_id: String,
    pub relpath: RelativeWorkPath,
    pub sha256: Sha256Digest,
    pub role: String,
    pub priority: u8,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RegionColorMapping {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<crate::RegionTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<crate::MaterialSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_material_ref_id: Option<String>,
    pub region_id: RegionId,
    pub character_id: Option<String>,
    pub state_id: Option<String>,
    pub swatch_key: String,
    pub srgb: [u8; 3],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Prepared,
    AwaitingHostRender,
    Submitted,
    Pending,
    ArtifactReceived,
    Validated,
    Composed,
    ReviewRequired,
    Accepted,
    Failed,
    Cancelled,
    OutcomeUnknown,
    Quarantined,
}
impl JobState {
    pub fn is_closed_unaccepted(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled | Self::Quarantined)
    }

    /// An independently reviewed page cannot settle a pending host submission.
    pub fn awaits_host_result(self) -> bool {
        matches!(
            self,
            Self::AwaitingHostRender
                | Self::Submitted
                | Self::Pending
                | Self::OutcomeUnknown
                | Self::ArtifactReceived
        )
    }

    pub fn validate_transition(self, next: Self) -> ColorizerResult<()> {
        use JobState::*;
        let allowed = match self {
            Prepared => matches!(next, AwaitingHostRender | Cancelled),
            AwaitingHostRender | Submitted | Pending => {
                matches!(
                    next,
                    Submitted | Pending | ArtifactReceived | Failed | Cancelled | OutcomeUnknown
                ) && !(self == Pending && next == Submitted)
            }
            OutcomeUnknown => matches!(
                next,
                Submitted | Pending | ArtifactReceived | Failed | Cancelled
            ),
            ArtifactReceived => matches!(next, Validated | Failed | Cancelled),
            Validated => matches!(next, Composed | Failed | Cancelled),
            Composed => matches!(next, ReviewRequired | Failed | Cancelled),
            ReviewRequired => matches!(next, Accepted | Failed | Cancelled),
            Accepted | Failed | Cancelled | Quarantined => false,
        } || (next == Quarantined
            && self != Accepted
            && !self.is_closed_unaccepted());
        if !allowed {
            return Err(ColorizerError::InvalidTransition(format!(
                "{self:?} to {next:?}"
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultOutcome {
    Submitted,
    Pending,
    Succeeded,
    Partial,
    Failed,
    Cancelled,
    OutcomeUnknown,
}

fn default_attempt_budget() -> u32 {
    DEFAULT_MAX_IMAGE_ATTEMPTS
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderJobRequest {
    pub schema_version: u32,
    pub render_job_id: String,
    pub page_id: PageId,
    pub crop_rect: [u32; 4],
    pub source_sha256: Sha256Digest,
    pub source_dims: [u32; 2],
    pub transform: CoordinateTransform,
    pub mode: ColorMode,
    #[serde(default)]
    pub references: Vec<JobReferenceInput>,
    pub mask_rev: u64,
    #[serde(default)]
    pub region_mappings: Vec<RegionColorMapping>,
    pub palette_rev: u64,
    pub style_rev: u64,
    pub scene_rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_approval_sha256: Option<Sha256Digest>,
    pub expected_role: ArtifactRole,
    pub prompt_text: String,
    #[serde(default)]
    pub forbidden_changes: Vec<String>,
    #[serde(default = "default_attempt_budget")]
    pub attempt_budget: u32,
}
impl RenderJobRequest {
    /// A scaled or padded output can still represent the entire source page.
    pub fn covers_page(&self, page: &crate::Page) -> bool {
        self.page_id == page.page_id
            && self.source_dims == [page.width, page.height]
            && self.crop_rect == [0, 0, page.width, page.height]
    }

    pub fn managed_request_digest(&self) -> ColorizerResult<Option<Sha256Digest>> {
        if self.cast_approval_sha256.is_none() {
            return Ok(None);
        }
        Ok(Some(Sha256Digest::from_bytes(&serde_json::to_vec(self)?)))
    }

    pub fn validate(&self) -> ColorizerResult<()> {
        crate::document::check_schema(self.schema_version)?;
        crate::digest::validate_id(&self.render_job_id)?;
        self.transform.validate()?;
        if self.expected_role != ArtifactRole::PaletteSheet {
            ResultArtifact::validate_dimensions(
                self.transform.dst_width,
                self.transform.dst_height,
            )?;
        }
        let [x, y, w, h] = self.crop_rect;
        if w != self.transform.src_width
            || h != self.transform.src_height
            || x.checked_add(w).is_none_or(|e| e > self.source_dims[0])
            || y.checked_add(h).is_none_or(|e| e > self.source_dims[1])
            || !(1..=DEFAULT_MAX_IMAGE_ATTEMPTS).contains(&self.attempt_budget)
            || self.prompt_text.trim().is_empty()
        {
            return Err(ColorizerError::Validation(
                "invalid job crop, prompt, or attempt budget".into(),
            ));
        }
        let mut refs = std::collections::BTreeSet::new();
        let mut regions = std::collections::BTreeSet::new();
        if self
            .references
            .iter()
            .any(|r| r.priority > 5 || !refs.insert(&r.ref_id))
            || self
                .region_mappings
                .iter()
                .any(|r| !regions.insert(&r.region_id))
        {
            return Err(ColorizerError::Validation(
                "duplicate job binding or invalid reference priority".into(),
            ));
        }
        for mapping in &self.region_mappings {
            if !mapping.materials.is_empty() && self.expected_role != ArtifactRole::PaletteSheet {
                let t = mapping.target.as_ref().ok_or_else(|| {
                    ColorizerError::Validation("missing character target raster".into())
                })?;
                let [x, y, w, h] = t.bounds;
                if t.label == 0
                    || mapping.region_id.as_str() != t.label.to_string()
                    || !t.labels_relpath.as_str().starts_with("masks/")
                    || w == 0
                    || h == 0
                    || x.checked_add(w)
                        .is_none_or(|s| s > self.source_dims[0] || !(x..s).contains(&t.interior[0]))
                    || y.checked_add(h)
                        .is_none_or(|s| s > self.source_dims[1] || !(y..s).contains(&t.interior[1]))
                {
                    return Err(ColorizerError::Validation(
                        "invalid character target geometry".into(),
                    ));
                }
            }
            let mut seen = std::collections::BTreeSet::new();
            for m in &mapping.materials {
                let id = crate::material_reference_id(
                    mapping.character_id.as_deref().unwrap_or(""),
                    mapping.state_id.as_deref().unwrap_or(""),
                    &mapping.swatch_key,
                    &m.source_sha256,
                    m.source_crop,
                )?;
                if m.ref_id != id
                    || !seen.insert(&m.ref_id)
                    || !self.references.iter().any(|r| {
                        r.ref_id == m.ref_id
                            && r.sha256 == m.patch_sha256
                            && r.priority == 0
                            && r.role == "character_material_patch"
                    })
                {
                    return Err(ColorizerError::Conflict(
                        "unbound character material patch".into(),
                    ));
                }
            }
            if let Some(selected) = &mapping.selected_material_ref_id
                && !seen.contains(selected)
            {
                return Err(ColorizerError::Conflict(
                    "unbound selected material patch".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptEventKind {
    SubmissionIntent,
    Transition,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AttemptEvent {
    pub kind: AttemptEventKind,
    pub recorded_utc: String,
    pub state: JobState,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RenderAttempt {
    pub attempt_id: String,
    pub render_job_id: String,
    pub job_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<Sha256Digest>,
    pub capabilities: HostCapabilities,
    pub state: JobState,
    pub created_utc: String,
    #[serde(default)]
    pub external_handle: Option<String>,
    #[serde(default)]
    pub events: Vec<AttemptEvent>,
}
impl RenderAttempt {
    pub fn begin(
        request: &RenderJobRequest,
        attempt_id: String,
        job_revision: u64,
        capabilities: HostCapabilities,
        prior: &[Self],
    ) -> ColorizerResult<Self> {
        request.validate()?;
        capabilities.validate()?;
        crate::digest::validate_id(&attempt_id)?;
        let request_sha256 = request.managed_request_digest()?;
        if prior.iter().any(|p| {
            p.attempt_id == attempt_id
                || p.render_job_id != request.render_job_id
                || p.request_sha256 != request_sha256
        }) {
            return Err(ColorizerError::Conflict(
                "attempt history belongs to another job or contains this ID".into(),
            ));
        }
        let used = u32::try_from(prior.len())
            .map_err(|_| ColorizerError::BudgetExhausted("image attempts".into()))?;
        reserve_attempt(used, request.attempt_budget, prior.last().map(|a| a.state))?;
        let created_utc = crate::document::now()?;
        let state = JobState::AwaitingHostRender;
        Ok(Self {
            attempt_id,
            render_job_id: request.render_job_id.clone(),
            job_revision,
            request_sha256,
            capabilities,
            state,
            created_utc: created_utc.clone(),
            external_handle: None,
            events: vec![AttemptEvent {
                kind: AttemptEventKind::SubmissionIntent,
                recorded_utc: created_utc,
                state,
            }],
        })
    }
    pub fn transition(&mut self, next: JobState) -> ColorizerResult<()> {
        self.state.validate_transition(next)?;
        let event = AttemptEvent {
            kind: AttemptEventKind::Transition,
            recorded_utc: crate::document::now()?,
            state: next,
        };
        self.state = next;
        self.events.push(event);
        Ok(())
    }
}
pub fn reserve_attempt(used: u32, budget: u32, previous: Option<JobState>) -> ColorizerResult<u32> {
    if budget == 0 || budget > DEFAULT_MAX_IMAGE_ATTEMPTS || used >= budget {
        return Err(ColorizerError::BudgetExhausted("image attempts".into()));
    }
    if used == 0 && previous.is_some()
        || used > 0 && !previous.is_some_and(JobState::is_closed_unaccepted)
    {
        return Err(ColorizerError::Conflict(
            "reconcile the existing attempt before reserving another".into(),
        ));
    }
    Ok(used + 1)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResultArtifact {
    pub relpath: RelativeWorkPath,
    pub role: ArtifactRole,
    pub sha256: Option<Sha256Digest>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
    pub is_original: bool,
}
impl ResultArtifact {
    /// Maximum encoded size accepted by the host exchange, including receipt checks.
    pub const MAX_BYTES: u64 = 128 << 20;
    pub const MAX_AXIS: u32 = 16_384;
    pub const MAX_PIXELS: u64 = 32 * 1024 * 1024;

    pub fn validate_dimensions(width: u32, height: u32) -> ColorizerResult<()> {
        if width == 0
            || height == 0
            || width > Self::MAX_AXIS
            || height > Self::MAX_AXIS
            || u64::from(width) * u64::from(height) > Self::MAX_PIXELS
        {
            return Err(ColorizerError::Validation(
                "image dimensions or pixel limit exceeded".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderJobResult {
    pub schema_version: u32,
    pub render_job_id: String,
    pub attempt_id: String,
    pub outcome: ResultOutcome,
    #[serde(default)]
    pub artifacts: Vec<ResultArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_transform: Option<CoordinateTransform>,
    #[serde(default)]
    pub reported_tool: Option<String>,
    #[serde(default)]
    pub reported_model: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}
impl RenderJobResult {
    /// Select the only original for the requested role, independent of list order.
    pub fn expected_original(&self, role: ArtifactRole) -> ColorizerResult<&ResultArtifact> {
        let mut matching = self
            .artifacts
            .iter()
            .filter(|a| a.role == role && a.is_original);
        let original = matching
            .next()
            .ok_or_else(|| ColorizerError::MissingArtifact("original of expected role".into()))?;
        if matching.next().is_some() {
            return Err(ColorizerError::Conflict(
                "multiple originals for the expected role".into(),
            ));
        }
        Ok(original)
    }

    pub fn validate_binding(
        &self,
        request: &RenderJobRequest,
        attempt: &RenderAttempt,
    ) -> ColorizerResult<JobState> {
        crate::document::check_schema(self.schema_version)?;
        if self.render_job_id != request.render_job_id
            || self.render_job_id != attempt.render_job_id
            || self.attempt_id != attempt.attempt_id
            || request.managed_request_digest()? != attempt.request_sha256
        {
            return Err(ColorizerError::Conflict(
                "result does not bind to the current job and attempt".into(),
            ));
        }
        if matches!(
            self.outcome,
            ResultOutcome::Succeeded | ResultOutcome::Partial
        ) {
            self.expected_original(request.expected_role)?;
            if attempt.state == JobState::ArtifactReceived {
                return Ok(if self.outcome == ResultOutcome::Succeeded {
                    JobState::Validated
                } else {
                    JobState::ArtifactReceived
                });
            }
            if matches!(
                attempt.state,
                JobState::Validated
                    | JobState::Composed
                    | JobState::ReviewRequired
                    | JobState::Accepted
            ) {
                // Ingestion must still verify that replayed original bytes match the receipt.
                return Ok(attempt.state);
            }
            attempt
                .state
                .validate_transition(JobState::ArtifactReceived)?;
            return Ok(if self.outcome == ResultOutcome::Succeeded {
                JobState::Validated
            } else {
                JobState::ArtifactReceived
            });
        }
        if !self.artifacts.is_empty() {
            return Err(ColorizerError::Validation(
                "status message cannot carry image artifacts".into(),
            ));
        }
        let next = match self.outcome {
            ResultOutcome::Submitted => JobState::Submitted,
            ResultOutcome::Pending => JobState::Pending,
            ResultOutcome::Failed => JobState::Failed,
            ResultOutcome::Cancelled => JobState::Cancelled,
            ResultOutcome::OutcomeUnknown => JobState::OutcomeUnknown,
            ResultOutcome::Succeeded | ResultOutcome::Partial => unreachable!(),
        };
        if attempt.state != next {
            attempt.state.validate_transition(next)?;
        }
        Ok(next)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuideProvenance {
    pub request_sha256: Sha256Digest,
    pub receipt_sha256: Sha256Digest,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValidatedCandidate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_provenance: Option<Box<GuideProvenance>>,
    pub render_job_id: String,
    pub attempt_id: String,
    pub artifact: ResultArtifact,
    pub sha256: Sha256Digest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_transform: Option<CoordinateTransform>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum IngestOutcome {
    StateUpdated,
    CandidateReady(ValidatedCandidate),
    Quarantined { reasons: Vec<String> },
}
