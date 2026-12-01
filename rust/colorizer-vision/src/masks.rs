use crate::{
    RegionMap, classify_page_image, detect_protection,
    regions::{assign_regions, census, region_map},
};
pub use colorcore_rs::MaskBuffers;
use colorizer_ir::{
    ArtworkCoverage, ColorizerError, ColorizerResult, DefectCode, DefectFinding, FindingSeverity,
    MaskCoverageStats, MaskSet, Page, RelativeWorkPath, ReviewLedger, ReviewVerdict,
    SCHEMA_VERSION, Sha256Digest, WorkRoot, mask_digest,
};
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    fs,
    io::{Cursor, Read, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug)]
pub struct ProtectionPolicy {
    pub halo: u32,
    pub min_editable_ratio: f32,
}
impl Default for ProtectionPolicy {
    fn default() -> Self {
        Self {
            halo: 2,
            min_editable_ratio: colorizer_ir::DEFAULT_EDITABLE_COVERAGE_FLOOR,
        }
    }
}

fn invalid(message: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(message.into())
}
fn counts(buffers: &MaskBuffers, n: usize) -> MaskCoverageStats {
    let count = |bytes: &[u8]| bytes.iter().filter(|&&v| v != 0).count() as u64;
    let p = count(&buffers.p);
    let e = count(&buffers.e);
    let u = count(&buffers.u);
    let ratio = |v| v as f32 / n as f32;
    MaskCoverageStats {
        total_pixels: n as u64,
        protected_pixels: p,
        editable_pixels: e,
        uncertain_pixels: u,
        protected_ratio: ratio(p),
        editable_ratio: ratio(e),
        uncertain_ratio: ratio(u),
    }
}
fn digest(
    page: &Page,
    revision: u64,
    buffers: &MaskBuffers,
    auto_p: Option<&[u8]>,
) -> ColorizerResult<Sha256Digest> {
    mask_digest(
        page,
        revision,
        [&buffers.p, &buffers.e, &buffers.u, &buffers.a],
        &buffers.r,
        auto_p,
    )
}
fn coverage_finding(page: &Page, actual: f32, floor: f32, regions: &mut RegionMap) {
    if page.classification != colorizer_ir::PageClassification::Colored && actual < floor {
        regions.findings.push(DefectFinding {
            code: DefectCode::RegionUnresolved,
            severity: FindingSeverity::HardFail,
            page_id: page.page_id.clone(),
            region_id: None,
            message: "Editable coverage is below policy; review protection and required artwork."
                .into(),
            measured_value: Some(f64::from(actual)),
            threshold: Some(f64::from(floor)),
        });
    }
}
fn png(image: &DynamicImage) -> ColorizerResult<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(output.into_inner())
}
fn mask_path(
    page: &Page,
    revision: u64,
    hash: &Sha256Digest,
    name: &str,
) -> ColorizerResult<RelativeWorkPath> {
    RelativeWorkPath::new(format!(
        "masks/{}-{revision}-{hash}-{name}.png",
        page.page_id
    ))
}
fn persist(
    root: &WorkRoot,
    relative: &RelativeWorkPath,
    data: impl AsRef<[u8]>,
) -> ColorizerResult<()> {
    let bytes = data.as_ref();
    let path = root.resolve(relative)?;
    match fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
    {
        Ok(mut f) => {
            if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
                drop(f);
                let _ = fs::remove_file(path);
                return Err(e.into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if Sha256Digest::from_file(&path)? != Sha256Digest::from_bytes(bytes) {
                return Err(ColorizerError::DigestMismatch(relative.to_string()));
            }
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
fn save(
    page: &Page,
    buffers: &MaskBuffers,
    auto_p: &[u8],
    revision: u64,
    regions: &RegionMap,
    root: &WorkRoot,
    artwork: Option<(ArtworkCoverage, Cow<'_, [u8]>)>,
) -> ColorizerResult<MaskSet> {
    let n = buffers.validate().map_err(|e| invalid(e.to_string()))?;
    let base = digest(page, revision, buffers, Some(auto_p))?;
    let mask_sha256 = match &artwork {
        Some((coverage, _)) => coverage.bind(&base)?,
        None => base,
    };
    let [p, e, u, a, r, auto_path] = ["p", "e", "u", "a", "r", "auto-p"]
        .map(|name| mask_path(page, revision, &mask_sha256, name));
    let auto_path = auto_path?;
    let masks = MaskSet {
        schema_version: SCHEMA_VERSION,
        page_id: page.page_id.clone(),
        revision,
        source_sha256: page.canonical_sha256.clone(),
        width: page.width,
        height: page.height,
        p_relpath: p?,
        auto_p_relpath: Some(auto_path.clone()),
        e_relpath: e?,
        u_relpath: u?,
        a_relpath: a?,
        r_relpath: r?,
        coverage: counts(buffers, n),
        reviewed_artwork: artwork.as_ref().map(|(coverage, _)| coverage.clone()),
        mask_sha256,
    };
    validate_mask_shape(page, &masks, buffers, regions)?;
    if let Some((_, bytes)) = artwork {
        persist(root, &masks.artwork_path()?, bytes)?;
    }
    for (path, bytes) in [
        (&masks.p_relpath, buffers.p.as_slice()),
        (&masks.e_relpath, buffers.e.as_slice()),
        (&masks.u_relpath, buffers.u.as_slice()),
        (&masks.a_relpath, buffers.a.as_slice()),
        (&auto_path, auto_p),
    ] {
        let image = crate::classify::mask_image(page.width, page.height, bytes.to_vec())
            .ok_or_else(|| invalid("mask raster dimensions"))?;
        persist(root, path, png(&DynamicImage::ImageLuma8(image))?)?;
    }
    let labels = image::ImageBuffer::from_raw(page.width, page.height, buffers.r.clone())
        .ok_or_else(|| invalid("region raster dimensions"))?;
    persist(
        root,
        &masks.r_relpath,
        png(&DynamicImage::ImageLuma16(labels))?,
    )?;
    Ok(masks)
}

#[derive(Deserialize, Serialize)]
struct MaskMetadata<'a> {
    mask_sha256: Sha256Digest,
    automatic_proposal: bool,
    reason: Option<&'a str>,
}

fn metadata_path(masks: &MaskSet) -> ColorizerResult<RelativeWorkPath> {
    RelativeWorkPath::new(format!(
        "masks/{}-{}-{}.meta.json",
        masks.page_id, masks.revision, masks.mask_sha256
    ))
}

fn record_metadata(
    root: &WorkRoot,
    masks: &MaskSet,
    automatic_proposal: bool,
    reason: Option<&str>,
) -> ColorizerResult<()> {
    persist(
        root,
        &metadata_path(masks)?,
        serde_json::to_vec(&MaskMetadata {
            mask_sha256: masks.mask_sha256.clone(),
            automatic_proposal,
            reason,
        })?,
    )
}

fn is_legacy_automatic_proposal(root: &WorkRoot, masks: &MaskSet) -> ColorizerResult<bool> {
    let metadata = read_optional(root, &metadata_path(masks)?, 32 * 1024)?;
    Ok(metadata
        .as_deref()
        .map(serde_json::from_slice::<MaskMetadata<'_>>)
        .transpose()?
        .is_some_and(|meta| meta.automatic_proposal && meta.mask_sha256 == masks.mask_sha256))
}

pub(crate) fn read_optional(
    root: &WorkRoot,
    path: &RelativeWorkPath,
    limit: u64,
) -> ColorizerResult<Option<Vec<u8>>> {
    let file = match fs::File::open(root.resolve(path)?) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ColorizerError::BudgetExhausted(
            "mask revision metadata".into(),
        ));
    }
    Ok(Some(bytes))
}

pub fn protection_reviewed(page: &Page, masks: &MaskSet, root: &WorkRoot) -> ColorizerResult<bool> {
    if page.review_rev.is_some() {
        return Ok(true);
    }
    let path = RelativeWorkPath::new("review/ledger.json")?;
    let Some(bytes) = read_optional(root, &path, 16 * 1024 * 1024)? else {
        return Ok(false);
    };
    let ledger: ReviewLedger = serde_json::from_slice(&bytes)?;
    if ledger.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(ledger.schema_version));
    }
    Ok(ledger.entries.iter().any(|entry| {
        entry.page_id == page.page_id
            && entry.mask_sha256 == masks.mask_sha256
            && entry.verdict == ReviewVerdict::Pass
    }))
}

/// Returns whether rebuilding would discard protection that is not known to be automatic.
pub fn has_confirmed_or_manual_protection(
    page: &Page,
    masks: &MaskSet,
    root: &WorkRoot,
) -> ColorizerResult<bool> {
    if protection_reviewed(page, masks, root)? {
        return Ok(true);
    }
    let current_p = load_mask_raster(page, root, &masks.p_relpath)?
        .into_luma8()
        .into_raw();
    let Some(auto_p) = load_auto_protection(page, masks, root)? else {
        return Ok(!is_legacy_automatic_proposal(root, masks)?);
    };
    if auto_p.len() != current_p.len() {
        return Err(invalid(
            "automatic protection length does not match current protection",
        ));
    }
    Ok(current_p
        .iter()
        .zip(&auto_p)
        .any(|(&current, &auto)| current != 0 && auto == 0))
}

pub fn build_masks(
    page: &Page,
    img: &DynamicImage,
    policy: &ProtectionPolicy,
    root: &WorkRoot,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    build_masks_retaining_uncertainty(page, img, policy, root, None)
}

/// Rebuild automatic masks while retaining the current revision's uncertainty.
/// The caller must have validated any prior U raster against its revision digest.
pub fn build_masks_retaining_uncertainty(
    page: &Page,
    img: &DynamicImage,
    policy: &ProtectionPolicy,
    root: &WorkRoot,
    prior_u: Option<&[u8]>,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    if img.dimensions() != (page.width, page.height)
        || prior_u.is_some_and(|u| u.len() as u64 != u64::from(page.width) * u64::from(page.height))
        || !(0.0..=1.0).contains(&policy.min_editable_ratio)
    {
        return Err(invalid("mask source dimensions or coverage policy"));
    }
    let detected = detect_protection(img, policy.halo)?;
    let (_, evidence) = classify_page_image(img);
    let n = detected.protected.len();
    let mut buffers = MaskBuffers {
        width: page.width,
        height: page.height,
        p: detected.protected,
        u: detected.uncertain,
        e: vec![0; n],
        a: vec![0; n],
        r: vec![0; n],
    };
    for (i, pixel) in img.to_rgba16().pixels().enumerate() {
        if prior_u.is_some_and(|u| u[i] != 0) {
            buffers.u[i] = 255;
            buffers.p[i] = 0;
            continue;
        }
        if evidence.colored_mask.as_raw()[i] != 0 {
            buffers.p[i] = 255;
        }
        if buffers.p[i] != 0 {
            buffers.u[i] = 0;
        } else if pixel.0[3] < u16::MAX {
            buffers.u[i] = 255;
        } else if buffers.u[i] == 0 {
            buffers.e[i] = 255;
            buffers.a[i] = 255;
        }
    }
    let mut regions = assign_regions(page.page_id.clone(), &mut buffers)?;
    coverage_finding(
        page,
        counts(&buffers, n).editable_ratio,
        policy.min_editable_ratio,
        &mut regions,
    );
    let revision = page
        .mask_rev
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("mask revisions".into()))?;
    let masks = save(page, &buffers, &buffers.p, revision, &regions, root, None)?;
    record_metadata(root, &masks, true, None)?;
    Ok((masks, buffers, regions))
}

pub fn validate_masks(
    page: &Page,
    masks: &MaskSet,
    buffers: &MaskBuffers,
    regions: &RegionMap,
    root: &WorkRoot,
) -> ColorizerResult<()> {
    validate_mask_shape(page, masks, buffers, regions)?;
    let auto_p = load_auto_protection(page, masks, root)?;
    masks.verify_digest(
        root,
        digest(page, masks.revision, buffers, auto_p.as_deref())?,
    )
}

fn validate_mask_shape(
    page: &Page,
    masks: &MaskSet,
    buffers: &MaskBuffers,
    regions: &RegionMap,
) -> ColorizerResult<()> {
    if masks.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(masks.schema_version));
    }
    let n = buffers.validate().map_err(|e| invalid(e.to_string()))?;
    if masks.revision == 0
        || masks.page_id != page.page_id
        || regions.page_id != page.page_id
        || masks.source_sha256 != page.canonical_sha256
        || (masks.width, masks.height) != (page.width, page.height)
        || (buffers.width, buffers.height) != (page.width, page.height)
        || (regions.width, regions.height) != (page.width, page.height)
    {
        return Err(invalid("mask identity or dimensions"));
    }
    if masks.coverage != counts(buffers, n) {
        return Err(ColorizerError::DigestMismatch("mask coverage".into()));
    }
    validate_paths(page, masks)?;
    if census(buffers)? != regions.regions {
        return Err(invalid(
            "region map bounds or census do not match the raster",
        ));
    }
    Ok(())
}

fn validate_paths(page: &Page, masks: &MaskSet) -> ColorizerResult<()> {
    for (actual, name) in [
        (&masks.p_relpath, "p"),
        (&masks.e_relpath, "e"),
        (&masks.u_relpath, "u"),
        (&masks.a_relpath, "a"),
        (&masks.r_relpath, "r"),
    ] {
        if actual != &mask_path(page, masks.revision, &masks.mask_sha256, name)? {
            return Err(invalid("invalid mask artifact binding"));
        }
    }
    Ok(())
}

fn load_mask_raster(
    page: &Page,
    root: &WorkRoot,
    relative: &RelativeWorkPath,
) -> ColorizerResult<DynamicImage> {
    decode_page_raster(page, fs::File::open(root.resolve(relative)?)?)
}

pub(crate) fn decode_page_raster(page: &Page, file: fs::File) -> ColorizerResult<DynamicImage> {
    let mut decoder =
        image::ImageReader::with_format(std::io::BufReader::new(file), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(page.width);
    limits.max_image_height = Some(page.height);
    decoder.limits(limits);
    let image = decoder.decode().map_err(|e| invalid(e.to_string()))?;
    if image.dimensions() != (page.width, page.height) {
        return Err(invalid("mask artifact dimensions"));
    }
    Ok(image)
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
    let DynamicImage::ImageLuma8(image) = load_mask_raster(page, root, path)? else {
        return Err(invalid(
            "automatic protection must be an 8-bit grayscale PNG",
        ));
    };
    Ok(Some(image.into_raw()))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MaskRevisionOptions<'a> {
    pub allow_false_positive_removal: bool,
    pub reason: Option<&'a str>,
    pub reviewed_artwork: Option<crate::ReviewedArtworkInput<'a>>,
}

pub fn apply_mask_revision(
    page: &mut Page,
    current: &MaskSet,
    override_mask: MaskBuffers,
    root: &WorkRoot,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    apply_mask_revision_with_options(
        page,
        current,
        override_mask,
        root,
        MaskRevisionOptions::default(),
    )
}

/// Change only numeric region labels. A previously inspected scope remains valid only when
/// the source and all four authorization planes match the verified current revision.
pub fn apply_label_revision(
    page: &mut Page,
    current: &MaskSet,
    buffers: MaskBuffers,
    root: &WorkRoot,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    revise(
        page,
        current,
        buffers,
        root,
        MaskRevisionOptions::default(),
        true,
    )
}

pub fn apply_mask_revision_with_options(
    page: &mut Page,
    current: &MaskSet,
    buffers: MaskBuffers,
    root: &WorkRoot,
    options: MaskRevisionOptions<'_>,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    revise(page, current, buffers, root, options, false)
}

fn revise(
    page: &mut Page,
    current: &MaskSet,
    mut override_mask: MaskBuffers,
    root: &WorkRoot,
    options: MaskRevisionOptions<'_>,
    labels_only: bool,
) -> ColorizerResult<(MaskSet, MaskBuffers, RegionMap)> {
    if page.mask_rev != Some(current.revision) {
        return Err(ColorizerError::StaleRevision {
            expected: page.mask_rev.unwrap_or_default(),
            actual: current.revision,
        });
    }
    override_mask
        .validate()
        .map_err(|e| invalid(e.to_string()))?;
    if current.schema_version != SCHEMA_VERSION {
        return Err(ColorizerError::SchemaVersion(current.schema_version));
    }
    if current.page_id != page.page_id
        || current.source_sha256 != page.canonical_sha256
        || (current.width, current.height) != (page.width, page.height)
        || (override_mask.width, override_mask.height) != (page.width, page.height)
    {
        return Err(invalid("mask revision source identity"));
    }
    validate_paths(page, current)?;
    let load = |relative| load_mask_raster(page, root, relative);
    let prior = MaskBuffers {
        width: page.width,
        height: page.height,
        p: load(&current.p_relpath)?.into_luma8().into_raw(),
        e: load(&current.e_relpath)?.into_luma8().into_raw(),
        u: load(&current.u_relpath)?.into_luma8().into_raw(),
        a: load(&current.a_relpath)?.into_luma8().into_raw(),
        r: load(&current.r_relpath)?.into_luma16().into_raw(),
    };
    let n = prior.validate().map_err(|e| invalid(e.to_string()))?;
    let auto_p = load_auto_protection(page, current, root)?;
    current.verify_digest(
        root,
        digest(page, current.revision, &prior, auto_p.as_deref())?,
    )?;
    if counts(&prior, n) != current.coverage {
        return Err(ColorizerError::DigestMismatch(
            "current mask revision".into(),
        ));
    }
    let mut auto_p = match auto_p {
        Some(bytes) => bytes,
        None if is_legacy_automatic_proposal(root, current)? => prior.p.clone(),
        None => vec![0; n],
    };
    let reviewed = protection_reviewed(page, current, root)?;
    let reason = options
        .reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    // Confirmed pixels stay locked after the page's review revision is cleared.
    for ((&was, &now), auto) in prior.p.iter().zip(&override_mask.p).zip(&mut auto_p) {
        if was != 0 && now == 0 {
            if reviewed {
                return Err(ColorizerError::Conflict(
                    "confirmed or unverified protection cannot be removed".into(),
                ));
            }
            if !options.allow_false_positive_removal || reason.is_none() {
                return Err(ColorizerError::Conflict(
                    "removing proposed protection requires an explicit correction and reason"
                        .into(),
                ));
            }
            if *auto == 0 {
                return Err(ColorizerError::Conflict(
                    "confirmed or unverified protection cannot be removed".into(),
                ));
            }
        }
        if reviewed || now == 0 {
            *auto = 0;
        } else if *auto != 0 {
            *auto = 255;
        }
    }
    if reason.is_some_and(|reason| reason.len() > 4096) {
        return Err(invalid("mask revision reason exceeds 4096 bytes"));
    }
    let revision = current
        .revision
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("mask revisions".into()))?;
    let mut regions = if override_mask.r.iter().any(|&id| id != 0) {
        region_map(page.page_id.clone(), &override_mask)?
    } else {
        assign_regions(page.page_id.clone(), &mut override_mask)?
    };
    let artwork = if labels_only {
        crate::artwork::inherit(page, current, &prior, &override_mask, root)?
            .map(|(receipt, bytes)| (receipt, Cow::Owned(bytes)))
    } else {
        options
            .reviewed_artwork
            .map(|input| {
                crate::artwork::measure(input, page, current, &override_mask, root)
                    .map(|coverage| (coverage, Cow::Borrowed(input.png)))
            })
            .transpose()?
    };
    let coverage = match &artwork {
        Some((review, _)) => review.editable_ratio(),
        None => counts(&override_mask, n).editable_ratio,
    };
    coverage_finding(
        page,
        coverage,
        ProtectionPolicy::default().min_editable_ratio,
        &mut regions,
    );
    let masks = save(
        page,
        &override_mask,
        &auto_p,
        revision,
        &regions,
        root,
        artwork,
    )?;
    record_metadata(root, &masks, false, reason)?;
    page.mask_rev = Some(revision);
    page.invalidate_color();
    Ok((masks, override_mask, regions))
}

pub fn render_mask_overlay_png(
    img: &DynamicImage,
    buffers: &MaskBuffers,
    out_path: impl AsRef<Path>,
) -> ColorizerResult<()> {
    buffers.validate().map_err(|e| invalid(e.to_string()))?;
    if img.dimensions() != (buffers.width, buffers.height) {
        return Err(invalid("overlay geometry does not match source"));
    }
    let mut output = img.to_rgba8();
    for (i, pixel) in output.pixels_mut().enumerate() {
        let tint = if buffers.p[i] != 0 {
            [240, 60, 55]
        } else if buffers.u[i] != 0 {
            [248, 195, 46]
        } else if buffers.e[i] != 0 {
            [42, 185, 96]
        } else {
            continue;
        };
        let [r, g, b, a] = pixel.0;
        let blend = |base: u8, mark: u8| ((u16::from(base) * 2 + u16::from(mark)) / 3) as u8;
        *pixel = Rgba([blend(r, tint[0]), blend(g, tint[1]), blend(b, tint[2]), a]);
    }
    fs::write(out_path, png(&DynamicImage::ImageRgba8(output))?)?;
    Ok(())
}
