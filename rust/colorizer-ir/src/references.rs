use crate::{
    ColorizerError, ColorizerResult, RelativeWorkPath, SCHEMA_VERSION, Sha256Digest, WorkRoot,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceSourceType {
    UserLocked,
    LocalColoredPage,
    OfficialMaterial,
    AnimeReference,
    VerifiedWeb,
    Provisional,
}
impl ReferenceSourceType {
    pub const fn priority(self) -> u8 {
        match self {
            Self::UserLocked => 0,
            Self::LocalColoredPage => 1,
            Self::OfficialMaterial => 2,
            Self::AnimeReference => 3,
            Self::VerifiedWeb => 4,
            Self::Provisional => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Approved,
    Provisional,
    Conflicted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    pub ref_id: String,
    pub local_relpath: RelativeWorkPath,
    pub sha256: Sha256Digest,
    pub source_type: ReferenceSourceType,
    pub priority: u8,
    #[serde(default)]
    pub source_page_url: Option<String>,
    #[serde(default)]
    pub image_url_sanitized: Option<String>,
    pub retrieved_utc: String,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub crop_rect: Option<[u32; 4]>,
    #[serde(default)]
    pub series_edition: Option<String>,
    #[serde(default)]
    pub character_id: Option<String>,
    #[serde(default)]
    pub state_id: Option<String>,
    #[serde(default)]
    pub lighting_note: Option<String>,
    pub status: ReviewStatus,
}

impl ReferenceRecord {
    /// Local/user-locked evidence may be unscoped. External evidence must identify
    /// its character, appearance, edition and provenance before authorizing a swatch.
    pub fn approves_binding(&self, character: &str, state: &str, part: &str) -> bool {
        let external = matches!(
            self.source_type,
            ReferenceSourceType::OfficialMaterial
                | ReferenceSourceType::AnimeReference
                | ReferenceSourceType::VerifiedWeb
        );
        let has_provenance = if self.source_type == ReferenceSourceType::VerifiedWeb {
            self.source_page_url.is_some() && self.image_url_sanitized.is_some()
        } else {
            self.source_page_url.is_some()
                || self
                    .attribution
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
        };
        let scoped_external = self.character_id.as_deref() == Some(character)
            && self.state_id.as_deref() == Some(state)
            && self
                .series_edition
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            && has_provenance
            && self
                .source_page_url
                .iter()
                .chain(&self.image_url_sanitized)
                .all(|url| safe_url(url) && !is_search_thumbnail_url(url));
        self.status == ReviewStatus::Approved
            && (!external || scoped_external)
            && self
                .character_id
                .as_deref()
                .is_none_or(|id| id == character)
            && self.state_id.as_deref().is_none_or(|id| id == state)
            && self.part.as_deref().is_none_or(|id| id == part)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceBankFile {
    pub schema_version: u32,
    #[serde(default)]
    pub records: Vec<ReferenceRecord>,
}
impl Default for ReferenceBankFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            records: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReferenceSubmission {
    pub schema_version: u32,
    #[serde(default)]
    pub records: Vec<ReferenceRecord>,
}

fn safe_url(value: &str) -> bool {
    value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .is_some_and(|rest| {
            let host = rest.split('/').next().unwrap_or_default();
            !host.is_empty()
                && !host.contains('@')
                && !rest.contains(['?', '#', '\\'])
                && !rest.chars().any(|c| c.is_control() || c.is_whitespace())
        })
}

fn is_search_thumbnail_url(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    [
        "tbn0.gstatic.com",
        "encrypted-tbn",
        "bing.net/th",
        "/thumb/",
        "thumbnail",
    ]
    .iter()
    .any(|pattern| url.contains(pattern))
}

pub fn ingest_references(
    root: &WorkRoot,
    bank: &mut ReferenceBankFile,
    submission: &ReferenceSubmission,
) -> ColorizerResult<Vec<ReferenceRecord>> {
    crate::document::check_schema(bank.schema_version)?;
    crate::document::check_schema(submission.schema_version)?;
    let mut ids = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for record in &bank.records {
        if ids.insert(record.ref_id.clone(), record.clone()).is_some()
            || record.character_id.is_none()
                && hashes
                    .insert(record.sha256.clone(), record.clone())
                    .is_some()
        {
            return Err(ColorizerError::DuplicateKey(
                "reference bank ID or digest".into(),
            ));
        }
    }
    let mut added = Vec::new();
    for record in &submission.records {
        crate::digest::validate_id(&record.ref_id)?;
        if !record.retrieved_utc.ends_with('Z')
            || time::OffsetDateTime::parse(
                &record.retrieved_utc,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
        {
            return Err(ColorizerError::Validation(
                "reference retrieval time must be an RFC 3339 UTC timestamp ending in Z".into(),
            ));
        }
        for id in record
            .character_id
            .iter()
            .chain(&record.state_id)
            .chain(&record.part)
        {
            crate::digest::validate_id(id)?;
        }
        let verified_web = record.source_type == ReferenceSourceType::VerifiedWeb;
        let approved = record.status == ReviewStatus::Approved;
        if (verified_web
            && (record.source_page_url.is_none() || record.image_url_sanitized.is_none()))
            || (approved && record.source_type == ReferenceSourceType::Provisional)
            || !record.local_relpath.as_str().starts_with("references/")
            || record.priority != record.source_type.priority()
            || record.part.is_some() && record.state_id.is_none()
            || record.state_id.is_some() && record.character_id.is_none()
            || record.crop_rect.is_some_and(|[x, y, w, h]| {
                w == 0 || h == 0 || x.checked_add(w).is_none() || y.checked_add(h).is_none()
            })
            || record
                .source_page_url
                .iter()
                .chain(&record.image_url_sanitized)
                .any(|url| {
                    !safe_url(url) || ((verified_web || approved) && is_search_thumbnail_url(url))
                })
        {
            return Err(ColorizerError::Validation(format!(
                "invalid reference metadata for {}",
                record.ref_id
            )));
        }
        if Sha256Digest::from_bounded_file(
            root.resolve(&record.local_relpath)?,
            crate::Page::MAX_INPUT_BYTES,
        )? != record.sha256
        {
            return Err(ColorizerError::DigestMismatch(
                record.local_relpath.to_string(),
            ));
        }
        if let Some(prior) = ids.get(&record.ref_id) {
            let mut replay = record.clone();
            replay.retrieved_utc.clone_from(&prior.retrieved_utc);
            if &replay != prior {
                return Err(ColorizerError::DuplicateKey(record.ref_id.clone()));
            }
            continue;
        }
        ids.insert(record.ref_id.clone(), record.clone());
        if record.character_id.is_none() {
            if let Some(prior) = hashes.get(&record.sha256) {
                let mut duplicate = record.clone();
                duplicate.ref_id.clone_from(&prior.ref_id);
                duplicate.local_relpath.clone_from(&prior.local_relpath);
                duplicate.retrieved_utc.clone_from(&prior.retrieved_utc);
                if &duplicate != prior {
                    return Err(ColorizerError::Conflict(format!(
                        "reference {} has conflicting provenance for existing reference {}",
                        record.ref_id, prior.ref_id
                    )));
                }
                continue;
            }
            hashes.insert(record.sha256.clone(), record.clone());
        }
        added.push(record.clone());
    }
    added.sort_by(|a, b| (a.priority, &a.ref_id).cmp(&(b.priority, &b.ref_id)));
    bank.records.extend(added.iter().cloned());
    bank.records
        .sort_by(|a, b| (a.priority, &a.ref_id).cmp(&(b.priority, &b.ref_id)));
    Ok(added)
}
