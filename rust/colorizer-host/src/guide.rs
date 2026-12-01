use crate::store::{path, read_bounded, read_json};
use colorizer_ir::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Receipt {
    schema_version: u32,
    method: String,
    page_id: PageId,
    source_sha256: Sha256Digest,
    request_sha256: Sha256Digest,
    candidate_sha256: Sha256Digest,
    support_sha256: Sha256Digest,
    mask_sha256: Option<Sha256Digest>,
}

#[derive(Deserialize)]
struct RequestBinding {
    page_id: PageId,
    source_sha256: Sha256Digest,
    mask_sha256: Option<Sha256Digest>,
}

pub(crate) fn origin(
    root: &WorkRoot,
    file: &RelativeWorkPath,
    digest: &Sha256Digest,
    job: &RenderJobRequest,
) -> ColorizerResult<Option<GuideProvenance>> {
    let Some(rest) = file.as_str().strip_prefix("guides/") else {
        return Ok(None);
    };
    let (id, filename) = rest
        .split_once('/')
        .ok_or_else(|| ColorizerError::Validation("invalid projected guide artifact".into()))?;
    if filename != "candidate.png" {
        return Err(ColorizerError::Validation(
            "expected a projected guide candidate".into(),
        ));
    }
    verify(root, &Sha256Digest::new(id)?, digest, job).map(Some)
}
pub(crate) fn verify(
    root: &WorkRoot,
    id: &Sha256Digest,
    digest: &Sha256Digest,
    job: &RenderJobRequest,
) -> ColorizerResult<GuideProvenance> {
    let prefix = format!("guides/{id}");
    let bytes = read_bounded(&path(root, format!("{prefix}/receipt.json"))?, 1024 * 1024)?;
    let receipt: Receipt = serde_json::from_slice(&bytes)?;
    let raw = read_bounded(&path(root, format!("{prefix}/request.json"))?, 1024 * 1024)?;
    let request: RequestBinding = serde_json::from_slice(&raw)?;
    if receipt.schema_version != 1
        || receipt.method != "source-chroma-v1"
        || receipt.page_id != job.page_id
        || receipt.source_sha256 != job.source_sha256
        || &receipt.candidate_sha256 != digest
        || &receipt.request_sha256 != id
        || request.page_id != receipt.page_id
        || request.source_sha256 != receipt.source_sha256
        || request.mask_sha256 != receipt.mask_sha256
        || Sha256Digest::from_bytes(&raw) != *id
        || Sha256Digest::from_file(path(root, format!("{prefix}/support.png"))?)?
            != receipt.support_sha256
    {
        return Err(ColorizerError::Conflict(
            "guide receipt does not bind to this page, support, candidate and request".into(),
        ));
    }
    if let Some(hash) = &receipt.mask_sha256 {
        let masks: MaskSet = read_json(&path(root, format!("masks/{}.json", job.page_id))?)?;
        if hash != &masks.mask_sha256 || masks.revision != job.mask_rev {
            return Err(ColorizerError::Conflict(
                "guide was projected with a different mask".into(),
            ));
        }
    }
    Ok(GuideProvenance {
        request_sha256: id.clone(),
        receipt_sha256: Sha256Digest::from_bytes(&bytes),
    })
}
