//! Read the exact PNG snapshots used to verify the plane and label identities.
use super::{MaskBuffers, counts, digest, invalid, mask_path};
use colorizer_ir::{
    ColorizerError, ColorizerResult, MaskSet, Page, RelativeWorkPath, SCHEMA_VERSION, Sha256Digest,
    WorkRoot,
};
use image::DynamicImage;

fn plane_bytes(root: &WorkRoot, path: &RelativeWorkPath, limit: u64) -> ColorizerResult<Vec<u8>> {
    if !path.as_str().starts_with("masks/") {
        return Err(invalid("expected a local mask artifact"));
    }
    crate::still::png_bytes(&root.resolve(path)?, limit.min(Page::MAX_PNG_BYTES))
}

pub(super) fn gray8(
    root: &WorkRoot,
    relative: &RelativeWorkPath,
    size: (u32, u32),
) -> ColorizerResult<Vec<u8>> {
    gray8_with_limit(root, relative, size, Page::MAX_PNG_BYTES, 256 << 20)
}

fn gray8_with_limit(
    root: &WorkRoot,
    relative: &RelativeWorkPath,
    size: (u32, u32),
    limit: u64,
    decode_limit: u64,
) -> ColorizerResult<Vec<u8>> {
    match crate::still::mask_png(&plane_bytes(root, relative, limit)?, size, 8, decode_limit)? {
        DynamicImage::ImageLuma8(img) => Ok(img.into_raw()),
        _ => Err(invalid("protection masks must be grayscale PNG8")),
    }
}

/// Read the native planes without converting color channels or label depths.
/// Callers must also check the manifest identity and the complete mask digest.
pub fn load_mask_buffers(root: &WorkRoot, masks: &MaskSet) -> ColorizerResult<MaskBuffers> {
    Ok(snapshot(root, masks, Page::MAX_PNG_BYTES, 256 << 20)?.0)
}

fn snapshot(
    root: &WorkRoot,
    masks: &MaskSet,
    limit: u64,
    decode_limit: u64,
) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    let (width, height) = (masks.width, masks.height);
    let read_plane =
        |p: &RelativeWorkPath| gray8_with_limit(root, p, (width, height), limit, decode_limit);
    let bytes = plane_bytes(root, &masks.r_relpath, limit)?;
    let r = match crate::still::mask_png(&bytes, (width, height), 16, decode_limit)? {
        DynamicImage::ImageLuma16(img) => img.into_raw(),
        _ => return Err(invalid("region IDs must be grayscale PNG16")),
    };
    let labels_sha256 = Sha256Digest::from_bytes(&bytes);
    drop(bytes);
    let out = MaskBuffers {
        width,
        height,
        p: read_plane(&masks.p_relpath)?,
        e: read_plane(&masks.e_relpath)?,
        u: read_plane(&masks.u_relpath)?,
        a: read_plane(&masks.a_relpath)?,
        r,
    };
    out.validate().map_err(|error| invalid(error.to_string()))?;
    Ok((out, labels_sha256))
}

/// Loads the optional revision-bound, 8-bit automatic protection plane.
pub fn load_auto_protection(
    page: &Page,
    masks: &MaskSet,
    root: &WorkRoot,
) -> ColorizerResult<Option<Vec<u8>>> {
    auto_protection_with_limit(page, masks, root, Page::MAX_PNG_BYTES, 256 << 20)
}

fn auto_protection_with_limit(
    page: &Page,
    masks: &MaskSet,
    root: &WorkRoot,
    limit: u64,
    decode_limit: u64,
) -> ColorizerResult<Option<Vec<u8>>> {
    let Some(path) = &masks.auto_p_relpath else {
        return Ok(None);
    };
    if path != &mask_path(page, masks.revision, &masks.mask_sha256, "auto-p")? {
        return Err(invalid("invalid automatic protection artifact binding"));
    }
    gray8_with_limit(root, path, (page.width, page.height), limit, decode_limit).map(Some)
}

/// Check the current revision, decoded coverage, automatic protection and digest.
/// The returned label digest always describes the bytes decoded for this snapshot.
pub fn load_verified_masks(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    load_verified_masks_with_limit(root, page, masks, Page::MAX_PNG_BYTES)
}

/// Bound each encoded plane before allocation, preserving full snapshot validation.
pub fn load_verified_masks_with_limit(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
    max_encoded_bytes: u64,
) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    load_verified_masks_with_buffer_limits(root, page, masks, max_encoded_bytes, 256 << 20)
}

/// Bound the current plane's encoded and decoder buffers after other planes are reserved.
pub fn load_verified_masks_with_buffer_budget(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
    budget: u64,
) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    let mut encoded = 0;
    for relative in [
        &masks.p_relpath,
        &masks.e_relpath,
        &masks.u_relpath,
        &masks.a_relpath,
        &masks.r_relpath,
    ]
    .into_iter()
    .chain(masks.auto_p_relpath.as_ref())
    {
        encoded = encoded.max(root.resolve(relative)?.metadata()?.len());
    }
    let minimum_decoded = u64::from(page.width)
        .checked_mul(u64::from(page.height))
        .and_then(|pixels| pixels.checked_mul(2));
    let decode = budget
        .checked_sub(encoded)
        .filter(|&remaining| minimum_decoded.is_some_and(|minimum| minimum <= remaining))
        .ok_or_else(|| {
            ColorizerError::BudgetExhausted("PNG file size and decoded mask buffers".into())
        })?;
    load_verified_masks_with_buffer_limits(root, page, masks, encoded, decode)
}

/// Bound both one encoded plane and the allocation allowance of its decoder.
pub fn load_verified_masks_with_buffer_limits(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
    max_encoded_bytes: u64,
    max_decode_bytes: u64,
) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    if masks.schema_version != SCHEMA_VERSION
        || masks.page_id != page.page_id
        || masks.revision == 0
        || Some(masks.revision) != page.mask_rev
        || masks.source_sha256 != page.canonical_sha256
        || (masks.width, masks.height) != (page.width, page.height)
    {
        return Err(invalid("stale mask identity"));
    }
    // Revisions that include automatic protection use content-addressed paths.
    // Older reviews may have simple names such as masks/p.png.
    if masks.auto_p_relpath.is_some() {
        super::validate_paths(page, masks)?;
    }
    let (buffers, labels_sha256) = snapshot(root, masks, max_encoded_bytes, max_decode_bytes)?;
    let auto = auto_protection_with_limit(page, masks, root, max_encoded_bytes, max_decode_bytes)?;
    masks.verify_digest(
        root,
        digest(page, masks.revision, &buffers, auto.as_deref())?,
    )?;
    if masks.coverage != counts(&buffers, buffers.p.len()) {
        return Err(ColorizerError::DigestMismatch("mask coverage".into()));
    }
    Ok((buffers, labels_sha256))
}
