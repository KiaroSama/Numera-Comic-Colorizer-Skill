use crate::{ColorizerError, ColorizerResult, PageId, RelativeWorkPath, Sha256Digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const SCHEMA_VERSION: u32 = 1;
/// PDF geometry records the effective crop and normalizes UserUnit coordinates to PDF points.
pub const PDF_GEOMETRY_VERSION: u32 = 3;

pub(crate) const fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

pub(crate) fn now() -> ColorizerResult<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| ColorizerError::Validation(e.to_string()))
}

pub(crate) fn check_schema(version: u32) -> ColorizerResult<()> {
    if version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(version));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    SingleImage,
    Folder,
    Cbz,
    Cbr,
    Pdf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpec {
    pub kind: SourceKind,
    pub original_name: String,
    pub page_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter_metadata: Option<ChapterMetadata>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChapterMetadata {
    pub title: Option<String>,
    pub series: Option<String>,
    pub number: Option<String>,
    pub volume: Option<String>,
    pub summary: Option<String>,
    pub writer: Option<String>,
    pub penciller: Option<String>,
    pub colorist: Option<String>,
    pub language_iso: Option<String>,
    pub manga: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageClassification {
    #[default]
    Monochrome,
    Colored,
    SpotColor,
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Initialized,
    InProgress,
    ReviewRequired,
    Blocked,
    Completed,
}

// Keep old project journal payloads byte-identical when reserialized.
fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfTransform {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub geometry_version: u32,
    pub dpi: f32,
    pub media_box: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_box: Option<[f32; 4]>,
    pub rotation_deg: u16,
    pub scale_x: f32,
    pub scale_y: f32,
}

impl PdfTransform {
    pub fn effective_box(&self) -> [f32; 4] {
        let [x0, y0, x1, y1] = self.media_box;
        self.crop_box.map_or(self.media_box, |[a, b, c, d]| {
            [x0.max(a), y0.max(b), x1.min(c), y1.min(d)]
        })
    }

    pub fn effective_display_size_pt(&self) -> (f32, f32) {
        let [x0, y0, x1, y1] = self.effective_box();
        let (w, h) = (x1 - x0, y1 - y0);
        if self.rotation_deg % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub page_id: PageId,
    pub source_order: usize,
    pub display_name: String,
    pub original_relpath: RelativeWorkPath,
    pub original_sha256: Sha256Digest,
    pub canonical_relpath: RelativeWorkPath,
    pub canonical_sha256: Sha256Digest,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub has_alpha: bool,
    #[serde(default)]
    pub exif_orientation: Option<u8>,
    pub icc_policy: String,
    #[serde(default)]
    pub pdf_transform: Option<PdfTransform>,
    pub is_spread: bool,
    pub classification: PageClassification,
    pub color_pixel_ratio: f32,
    #[serde(default)]
    pub mask_rev: Option<u64>,
    #[serde(default)]
    pub layer_rev: Option<u64>,
    #[serde(default)]
    pub rendered_rev: Option<u64>,
    #[serde(default)]
    pub review_rev: Option<u64>,
}

impl Page {
    /// Import and verification must agree on the maximum length of a single image.
    pub const MAX_IMAGE_BYTES: u64 = 128 << 20;
    /// Shared ceiling for chapter PDFs, canonical PNGs and reference crops.
    /// Re-encoding a 16-bit page can exceed the original image size.
    pub const MAX_INPUT_BYTES: u64 = 512 << 20;
    /// Native masks and rendered pages use the smaller review budget.
    pub const MAX_PNG_BYTES: u64 = 256 << 20;

    pub fn original_byte_limit(&self) -> u64 {
        if self.pdf_transform.is_some() {
            Self::MAX_INPUT_BYTES
        } else {
            Self::MAX_IMAGE_BYTES
        }
    }

    /// The artifact revision a review must bind to. An unchanged colored page
    /// uses revision zero without creating a layer or a rendered copy.
    pub fn review_artifact_revision(&self) -> Option<u64> {
        match self.rendered_rev {
            Some(0) => None,
            None if self.classification == PageClassification::Colored
                && self.layer_rev.is_none() =>
            {
                Some(0)
            }
            revision => revision,
        }
    }

    /// Whether the current render or unchanged colored source has been reviewed.
    pub fn has_current_review(&self) -> bool {
        self.review_artifact_revision()
            .is_some_and(|revision| self.review_rev == Some(revision))
    }

    pub fn invalidate_color(&mut self) {
        self.layer_rev = None;
        self.rendered_rev = None;
        self.review_rev = None;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub project_id: String,
    pub revision: u64,
    pub created_utc: String,
    pub updated_utc: String,
    pub source_spec: SourceSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_direction: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted_input_entries: Vec<String>,
    #[serde(default)]
    pub pages: Vec<Page>,
    #[serde(default)]
    pub color_bible_rev: Option<u64>,
    #[serde(default)]
    pub style_lock_rev: Option<u64>,
    #[serde(default)]
    pub scene_context_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cast_scope_active: bool,
    pub status: ProjectStatus,
    pub software_version: String,
}

impl Project {
    pub fn new(
        project_id: impl Into<String>,
        source_spec: SourceSpec,
        software_version: impl Into<String>,
    ) -> ColorizerResult<Self> {
        let project_id = project_id.into();
        crate::digest::validate_id(&project_id)?;
        let created_utc = now()?;
        Ok(Self {
            schema_version: SCHEMA_VERSION,
            project_id,
            revision: 0,
            updated_utc: created_utc.clone(),
            created_utc,
            source_spec,
            reading_direction: None,
            omitted_input_entries: Vec::new(),
            pages: Vec::new(),
            color_bible_rev: None,
            style_lock_rev: None,
            scene_context_rev: None,
            cast_scope_active: false,
            status: ProjectStatus::Initialized,
            software_version: software_version.into(),
        })
    }

    pub fn validate(&self) -> ColorizerResult<()> {
        check_schema(self.schema_version)?;
        crate::digest::validate_id(&self.project_id)?;
        if self.source_spec.page_count != self.pages.len()
            || self.source_spec.original_name.trim().is_empty()
            || self.software_version.trim().is_empty()
        {
            return Err(ColorizerError::Validation(
                "invalid source census or missing metadata".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        let mut canonicals = BTreeSet::new();
        for (i, page) in self.pages.iter().enumerate() {
            if page.rendered_rev == Some(0) {
                return Err(ColorizerError::Validation(format!(
                    "page {} has a zero render revision",
                    page.page_id
                )));
            }
            if !ids.insert(&page.page_id)
                || !canonicals.insert(page.canonical_relpath.as_str().to_lowercase())
            {
                return Err(ColorizerError::DuplicateKey(
                    "page ID or canonical path".into(),
                ));
            }
            if i != page.source_order
                || page.width == 0
                || page.height == 0
                || page.bit_depth == 0
                || !(0.0..=1.0).contains(&page.color_pixel_ratio)
                || page.exif_orientation.is_some_and(|n| !(1..=8).contains(&n))
                || !page.original_relpath.as_str().starts_with("originals/")
                || !page.canonical_relpath.as_str().starts_with("source/")
            {
                return Err(ColorizerError::Validation(format!(
                    "invalid page geometry, order, or paths for {}",
                    page.page_id
                )));
            }
            if let Some(pdf) = &page.pdf_transform
                && (![pdf.dpi, pdf.scale_x, pdf.scale_y]
                    .into_iter()
                    .all(|n| n.is_finite() && n > 0.)
                    || !pdf.media_box.into_iter().all(f32::is_finite)
                    || pdf
                        .crop_box
                        .is_some_and(|b| !b.into_iter().all(f32::is_finite))
                    || {
                        let (w, h) = pdf.effective_display_size_pt();
                        ![w, h].into_iter().all(|n| n.is_finite() && n > 0.0)
                    }
                    || !matches!(pdf.rotation_deg, 0 | 90 | 180 | 270))
            {
                return Err(ColorizerError::Validation("invalid PDF transform".into()));
            }
        }
        Ok(())
    }
}
