use crate::store::{path, read_bounded, read_json};
use colorizer_ir::*;
use serde::Deserialize;

#[derive(Deserialize, PartialEq, Eq)]
struct Identity {
    schema_version: u32,
    page_id: PageId,
    source_sha256: Sha256Digest,
    donor_page_id: PageId,
    donor_source_sha256: Sha256Digest,
    mask_sha256: Option<Sha256Digest>,
}
#[derive(Deserialize)]
struct Receipt {
    #[serde(flatten)]
    identity: Identity,
    method: String,
    request_sha256: Sha256Digest,
    candidate_sha256: Sha256Digest,
    support_sha256: Sha256Digest,
    guide_sha256: Sha256Digest,
    art_sha256: Sha256Digest,
    target_guard_sha256: Sha256Digest,
    donor_guard_sha256: Sha256Digest,
    candidate_relpath: RelativeWorkPath,
    support_relpath: RelativeWorkPath,
    width: u32,
    height: u32,
    registered_panels: usize,
}
#[derive(Deserialize)]
struct FileBinding {
    sha256: Sha256Digest,
}
#[derive(Deserialize)]
struct RequestBinding {
    #[serde(flatten)]
    identity: Identity,
    guide: FileBinding,
    art: FileBinding,
    target_guard: FileBinding,
    donor_guard: FileBinding,
    panels: Vec<serde::de::IgnoredAny>,
}
fn conflict(reason: &str) -> ColorizerError {
    ColorizerError::Conflict(reason.into())
}

fn native_grid(
    job: &RenderJobRequest,
    role: ArtifactRole,
    t: &CoordinateTransform,
) -> ColorizerResult<()> {
    let [w, h] = job.source_dims;
    if role != ArtifactRole::ColorProposal
        || job.expected_role != ArtifactRole::ColorProposal
        || job.crop_rect != [0, 0, w, h]
        || [t.src_width, t.src_height] != [w, h]
        || [t.dst_width, t.dst_height] != [w, h]
        || t.pad_left != 0
        || t.pad_top != 0
        || t.scale_x != 1.
        || t.scale_y != 1.
    {
        return Err(conflict(
            "a projected guide requires a whole-page color proposal with an identity transform",
        ));
    }
    Ok(())
}

pub(crate) fn origin(
    root: &WorkRoot,
    artifact: &ResultArtifact,
    digest: &Sha256Digest,
    job: &RenderJobRequest,
    transform: &CoordinateTransform,
) -> ColorizerResult<Option<Box<GuideProvenance>>> {
    let Some(rest) = artifact.relpath.as_str().strip_prefix("guides/") else {
        return Ok(None);
    };
    let (id, filename) = rest
        .split_once('/')
        .ok_or_else(|| conflict("invalid projected guide artifact"))?;
    if filename != "candidate.png" {
        return Err(conflict("expected a projected guide candidate"));
    }
    native_grid(job, artifact.role, transform)?;
    verify(root, &Sha256Digest::new(id)?, digest, job, None).map(|p| Some(Box::new(p)))
}

pub(crate) fn verify_stored(
    root: &WorkRoot,
    candidate: &ValidatedCandidate,
    digest: &Sha256Digest,
    job: &RenderJobRequest,
    transform: &CoordinateTransform,
    buffer_bytes: Option<u64>,
) -> ColorizerResult<()> {
    if let Some(proof) = &candidate.guide_provenance {
        native_grid(job, candidate.artifact.role, transform)?;
        if verify(root, &proof.request_sha256, digest, job, buffer_bytes)? != **proof {
            return Err(ColorizerError::DigestMismatch(
                "projected guide receipt".into(),
            ));
        }
    }
    Ok(())
}

fn verify(
    root: &WorkRoot,
    id: &Sha256Digest,
    digest: &Sha256Digest,
    job: &RenderJobRequest,
    buffer_bytes: Option<u64>,
) -> ColorizerResult<GuideProvenance> {
    let prefix = format!("guides/{id}");
    let receipt_path = path(root, format!("{prefix}/receipt.json"))?;
    let request_path = path(root, format!("{prefix}/request.json"))?;
    let mut metadata_limits = [1024 * 1024; 2];
    let error = || ColorizerError::BudgetExhausted("projected guide support buffers".into());
    let buffer_bytes = if let Some(buffer_bytes) = buffer_bytes {
        for (limit, path) in metadata_limits
            .iter_mut()
            .zip([&receipt_path, &request_path])
        {
            *limit = (*limit).min(path.metadata()?.len());
        }
        let metadata_bytes = metadata_limits.iter().sum::<u64>() * 16 + 8192;
        Some(buffer_bytes.checked_sub(metadata_bytes).ok_or_else(error)?)
    } else {
        None
    };
    let bytes = read_bounded(&receipt_path, metadata_limits[0])?;
    let receipt: Receipt = serde_json::from_slice(&bytes)?;
    let raw = read_bounded(&request_path, metadata_limits[1])?;
    let request: RequestBinding = serde_json::from_slice(&raw)?;
    if receipt.identity.schema_version != 1
        || receipt.method != "source-chroma-v1"
        || receipt.identity != request.identity
        || receipt.identity.page_id != job.page_id
        || receipt.identity.source_sha256 != job.source_sha256
        || &receipt.candidate_sha256 != digest
        || &receipt.request_sha256 != id
        || Sha256Digest::from_bytes(&raw) != *id
        || receipt.guide_sha256 != request.guide.sha256
        || receipt.art_sha256 != request.art.sha256
        || receipt.target_guard_sha256 != request.target_guard.sha256
        || receipt.donor_guard_sha256 != request.donor_guard.sha256
        || receipt.candidate_relpath.as_str() != format!("{prefix}/candidate.png")
        || receipt.support_relpath.as_str() != format!("{prefix}/support.png")
        || [receipt.width, receipt.height] != job.source_dims
        || request.panels.len() != receipt.registered_panels
        || !(1..=256).contains(&receipt.registered_panels)
    {
        return Err(conflict(
            "guide receipt does not match the page, donor, masks, registration or candidate",
        ));
    }
    let support_path = root.resolve(&receipt.support_relpath)?;
    let mut cap = 128 << 20;
    if let Some(buffer_bytes) = buffer_bytes {
        let decoded = u64::from(receipt.width)
            .checked_mul(u64::from(receipt.height))
            .and_then(|pixels| pixels.checked_mul(8))
            .ok_or_else(error)?;
        cap = cap.min(buffer_bytes.checked_sub(decoded).ok_or_else(error)?);
        if support_path.metadata()?.len() > cap {
            return Err(error());
        }
    }
    let support = read_bounded(&support_path, cap)?;
    if Sha256Digest::from_bytes(&support) != receipt.support_sha256 {
        return Err(conflict("projected guide support digest mismatch"));
    }
    colorizer_vision::decode_guide_mask(&support, (receipt.width, receipt.height))?;
    if let Some(hash) = &receipt.identity.mask_sha256 {
        let masks: MaskSet = read_json(&path(root, format!("masks/{}.json", job.page_id))?)?;
        if hash != &masks.mask_sha256 || masks.revision != job.mask_rev {
            return Err(conflict("guide was projected with a different mask"));
        }
    }
    Ok(GuideProvenance {
        request_sha256: id.clone(),
        receipt_sha256: Sha256Digest::from_bytes(&bytes),
    })
}
