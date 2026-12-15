//! Read the exact PNG snapshots used to verify the plane and label identities.
use super::{MaskBuffers, counts, digest, invalid, mask_path};
use colorizer_ir::{
    ColorizerError, ColorizerResult, MaskSet, Page, RelativeWorkPath, SCHEMA_VERSION, Sha256Digest,
    WorkRoot,
};
use image::DynamicImage;

fn plane_bytes(root: &WorkRoot, path: &RelativeWorkPath) -> ColorizerResult<Vec<u8>> {
    if !path.as_str().starts_with("masks/") {
        return Err(invalid("expected a local mask artifact"));
    }
    crate::still::png_bytes(&root.resolve(path)?, colorizer_ir::Page::MAX_PNG_BYTES)
}

pub(super) fn gray8(
    root: &WorkRoot,
    relative: &RelativeWorkPath,
    size: (u32, u32),
) -> ColorizerResult<Vec<u8>> {
    match crate::still::mask_png(&plane_bytes(root, relative)?, size, 8)? {
        DynamicImage::ImageLuma8(img) => Ok(img.into_raw()),
        _ => Err(invalid("protection masks must be grayscale PNG8")),
    }
}

/// Read the native planes without converting color channels or label depths.
/// Callers must also check the manifest identity and the complete mask digest.
pub fn load_mask_buffers(root: &WorkRoot, masks: &MaskSet) -> ColorizerResult<MaskBuffers> {
    Ok(snapshot(root, masks)?.0)
}

fn snapshot(root: &WorkRoot, masks: &MaskSet) -> ColorizerResult<(MaskBuffers, Sha256Digest)> {
    let (width, height) = (masks.width, masks.height);
    let read_plane = |p: &RelativeWorkPath| gray8(root, p, (width, height));
    let bytes = plane_bytes(root, &masks.r_relpath)?;
    let r = match crate::still::mask_png(&bytes, (width, height), 16)? {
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
    let Some(path) = &masks.auto_p_relpath else {
        return Ok(None);
    };
    if path != &mask_path(page, masks.revision, &masks.mask_sha256, "auto-p")? {
        return Err(invalid("invalid automatic protection artifact binding"));
    }
    gray8(root, path, (page.width, page.height)).map(Some)
}

/// Check the current revision, decoded coverage, automatic protection and digest.
/// The returned label digest always describes the bytes decoded for this snapshot.
pub fn load_verified_masks(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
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
    let (buffers, labels_sha256) = snapshot(root, masks)?;
    let auto = load_auto_protection(page, masks, root)?;
    masks.verify_digest(
        root,
        digest(page, masks.revision, &buffers, auto.as_deref())?,
    )?;
    if masks.coverage != counts(&buffers, buffers.p.len()) {
        return Err(ColorizerError::DigestMismatch("mask coverage".into()));
    }
    Ok((buffers, labels_sha256))
}
