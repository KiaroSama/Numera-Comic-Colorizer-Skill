use crate::{cli::Guide, files::*};
use colorcore_rs::{
    BitDepth, CanonicalImage,
    guide_projection::{GuideInputs, GuidePanel, Landmarks, project_guide},
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageId, RelativeWorkPath, Sha256Digest, WorkRoot,
};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageFormat, ImageReader};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileBinding {
    path: RelativeWorkPath,
    sha256: Sha256Digest,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlPanel {
    bounds: [u32; 4],
    target: Landmarks,
    donor: Landmarks,
    guide: Landmarks,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema_version: u32,
    page_id: PageId,
    source_sha256: Sha256Digest,
    donor_page_id: PageId,
    donor_source_sha256: Sha256Digest,
    mask_sha256: Option<Sha256Digest>,
    guide: FileBinding,
    art: FileBinding,
    target_guard: FileBinding,
    donor_guard: FileBinding,
    panels: Vec<ControlPanel>,
}

#[derive(Clone, Copy)]
struct Budget(u64);

fn exceeded(stage: &str) -> ColorizerError {
    ColorizerError::BudgetExhausted(format!("guide projection {stage} exceeds --budget-mib"))
}

impl Budget {
    fn after(self, bytes: u64, stage: &str) -> ColorizerResult<Self> {
        self.0
            .checked_sub(bytes)
            .map(Self)
            .ok_or_else(|| exceeded(stage))
    }

    fn metadata(self, root: &WorkRoot, names: &[&str]) -> ColorizerResult<Self> {
        names
            .iter()
            .try_fold(self, |budget, name| match path(root, *name)?.metadata() {
                Ok(info) if info.is_file() => {
                    // Serialized input, parsed records and transaction copies.
                    let charge = info
                        .len()
                        .checked_mul(16)
                        .ok_or_else(|| exceeded("metadata"))?;
                    budget.after(charge, "metadata")
                }
                Ok(_) => Err(invalid("guide metadata must be a regular file")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(budget),
                Err(error) => Err(error.into()),
            })
    }
}

fn bounded(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() {
        return Err(invalid("guide input must be a regular file"));
    }
    if info.len() > max {
        return Err(exceeded("encoded input"));
    }
    let len = usize::try_from(info.len()).map_err(|_| exceeded("encoded input"))?;
    let mut buffer = vec![0; len];
    file.read_exact(&mut buffer)?;
    if file.read(&mut [0])? != 0 {
        return Err(exceeded("encoded input"));
    }
    Ok(buffer)
}

fn asset_path(dir: &Path, input: &FileBinding) -> ColorizerResult<std::path::PathBuf> {
    let file = dir.join(input.path.as_str()).canonicalize()?;
    if !file.starts_with(dir) {
        return Err(invalid("guide asset escaped the request directory"));
    }
    Ok(file)
}

fn pixels((width, height): (u32, u32), max: u64) -> ColorizerResult<u64> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > max {
        return Err(exceeded("pixel count"));
    }
    Ok(count)
}

fn decoded(
    file: &Path,
    digest: &Sha256Digest,
    mask_dims: Option<(u32, u32)>,
    budget: Budget,
) -> ColorizerResult<DynamicImage> {
    let bytes = bounded(file, budget.0.min(128 << 20))?;
    if Sha256Digest::from_bytes(&bytes) != *digest {
        return Err(invalid("guide asset digest mismatch"));
    }
    colorizer_vision::still::inspect_still(&bytes, ImageFormat::Png)?;
    let [w, h] = bytes
        .get(16..24)
        .and_then(|dims| dims.as_chunks::<4>().0.first_chunk::<2>())
        .copied()
        .map(|dims| dims.map(u32::from_be_bytes))
        .ok_or_else(|| invalid("missing PNG dimensions"))?;
    let max = if mask_dims.is_some() {
        64 << 20
    } else {
        32 << 20
    };
    let count = pixels((w, h), max)?;
    if mask_dims.is_some_and(|dims| dims != (w, h)) {
        return Err(invalid("guide PNG dimensions do not match the page"));
    }
    let decoded_bytes = if mask_dims.is_some() {
        if bytes.get(24..26) != Some(&[8, 0]) {
            return Err(invalid("projected guide mask must be grayscale PNG8"));
        }
        // A malformed PNG can still declare a transparency chunk and decode as LA8.
        count * 2
    } else {
        count * if bytes.get(24) == Some(&16) { 8 } else { 4 }
    };
    // The PNG decoder's own limits and the image output buffer are separate allocations.
    let codec = budget
        .after(bytes.len() as u64, "encoded input")?
        .after(decoded_bytes, "decoded PNG pixels")?;
    codec.after(decoded_bytes, "PNG decoder")?;
    if mask_dims.is_none() {
        budget.after(decoded_bytes * 2, "guide canonical conversion")?;
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    let decoder_cap = if mask_dims.is_some() {
        128 << 20
    } else {
        384 << 20
    };
    limits.max_alloc = Some(codec.0.min(decoder_cap));
    reader.limits(limits);
    reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => exceeded("PNG decoder"),
        _ => invalid(error.to_string()),
    })
}

fn native_source(root: &WorkRoot, page: &Page, budget: Budget) -> ColorizerResult<CanonicalImage> {
    let dims = (page.width, page.height);
    let count = pixels(dims, 64 << 20)?;
    budget.after(count * 16, "source canonical conversion")?;
    let file = root.resolve(&page.canonical_relpath)?;
    let encoded = file.metadata()?.len().min(Page::MAX_INPUT_BYTES);
    let decode = budget
        .after(encoded, "encoded source")?
        .after(count * 8, "decoded source")?;
    canonical(
        colorizer_vision::still::verified_png_with_buffer_limits(
            &file,
            dims,
            &page.canonical_sha256,
            encoded,
            decode.0,
        )?,
        page.bit_depth,
    )
}

fn mask(
    dir: &Path,
    binding: &FileBinding,
    dims: (u32, u32),
    budget: Budget,
) -> ColorizerResult<Vec<u8>> {
    let DynamicImage::ImageLuma8(image) = decoded(
        &asset_path(dir, binding)?,
        &binding.sha256,
        Some(dims),
        budget,
    )?
    else {
        return Err(invalid("projected guide mask must be grayscale PNG8"));
    };
    let values = image.into_raw();
    if values.iter().any(|&value| !matches!(value, 0 | 255)) {
        return Err(invalid("projected guide mask must be binary"));
    }
    Ok(values)
}

struct PngOutput {
    bytes: Vec<u8>,
    max: usize,
    exceeded: bool,
}

impl Write for PngOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.max - self.bytes.len() {
            self.exceeded = true;
            return Err(io::Error::other("encoded PNG exceeds memory budget"));
        }
        self.bytes
            .try_reserve_exact(bytes.len())
            .map_err(io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode(
    samples: &[u8],
    (width, height): (u32, u32),
    color: ExtendedColorType,
    budget: Budget,
) -> ColorizerResult<Vec<u8>> {
    // Fast PNG can retain both compressed attempts, including Vec growth, and two filter rows.
    let filtered = samples.len() as u64 + u64::from(height);
    let rows = (samples.len() as u64 / u64::from(height) + 1) * 4;
    let endian = if color == ExtendedColorType::Rgba16 {
        samples.len() as u64
    } else {
        0
    };
    let bytes = budget
        .after(filtered * 6 + rows + (128 << 10), "PNG encoder")?
        .after(endian, "PNG sample byte order")?;
    let mut out = PngOutput {
        bytes: Vec::new(),
        max: usize::try_from(bytes.0).map_err(|_| exceeded("encoded PNG"))?,
        exceeded: false,
    };
    #[cfg(target_endian = "big")]
    let native: Vec<u8>;
    #[cfg(target_endian = "big")]
    let samples = if color == ExtendedColorType::Rgba16 {
        native = samples
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|b| [b[1], b[0]])
            .collect();
        &native
    } else {
        samples
    };
    let result =
        image::codecs::png::PngEncoder::new(&mut out).write_image(samples, width, height, color);
    result.map_err(|error| {
        if out.exceeded {
            exceeded("encoded PNG")
        } else {
            invalid(error.to_string())
        }
    })?;
    Ok(out.bytes)
}
fn check_page<'a>(
    project: &'a colorizer_ir::Project,
    id: &str,
    bound: &PageId,
    hash: &Sha256Digest,
) -> ColorizerResult<&'a Page> {
    let page = pages(project, Some(id))?[0];
    if &page.page_id != bound || &page.canonical_sha256 != hash {
        return Err(invalid(
            "projection request does not match the canonical edition page",
        ));
    }
    Ok(page)
}
pub(crate) fn run(action: Guide) -> ColorizerResult<Value> {
    let Guide::Project {
        project: target_path,
        page,
        donor_project,
        donor_page,
        request,
        budget_mib,
    } = action;
    let budget = Budget(
        budget_mib
            .checked_mul(1 << 20)
            .ok_or_else(|| exceeded("limit"))?,
    )
    .after(64 << 10, "working metadata")?;
    let request = request.canonicalize()?;
    let dir = request
        .parent()
        .ok_or_else(|| invalid("missing guide request directory"))?;
    let raw = bounded(&request, (1 << 20).min(budget.0 / 8))?;
    let budget = budget.after(raw.len() as u64 * 8, "request metadata")?;
    let id = Sha256Digest::from_bytes(&raw);
    let req: Request = serde_json::from_slice(&raw)?;
    if req.schema_version != 1 {
        return Err(invalid("unsupported guide request version"));
    }
    if !(1..=256).contains(&req.panels.len()) {
        return Err(invalid("one to 256 guide panels required"));
    }
    let state_files = [
        "project.json",
        "project.intent.json",
        "artifacts.intent.json",
    ];
    let donor_root = open(&donor_project)?;
    let (budget, donor_project) = {
        let _lock = donor_root.lock()?;
        let budget = budget.metadata(&donor_root, &state_files)?;
        (budget, colorizer_ir::load_project_unlocked(&donor_root)?)
    };
    let donor_page = check_page(
        &donor_project,
        &donor_page,
        &req.donor_page_id,
        &req.donor_source_sha256,
    )?;
    let root = open(&target_path)?;
    let _lock = root.lock()?;
    let budget = budget.metadata(&root, &state_files)?;
    let destination = colorizer_ir::load_project_unlocked(&root)?;
    let target_page = check_page(&destination, &page, &req.page_id, &req.source_sha256)?;
    let target_dims = (target_page.width, target_page.height);
    let donor_dims = (donor_page.width, donor_page.height);
    let target_pixels = pixels(target_dims, 64 << 20)?;
    let donor_pixels = pixels(donor_dims, 64 << 20)?;
    let art = mask(dir, &req.art, target_dims, budget)?;
    let mut target_guard = mask(
        dir,
        &req.target_guard,
        target_dims,
        budget.after(target_pixels, "art mask")?,
    )?;
    let with_target_masks = budget.after(2 * target_pixels, "target masks")?;
    let current_mask = if target_page.mask_rev.is_some() {
        let masks = with_target_masks
            .metadata(
                &root,
                &[
                    &format!("masks/{}.json", target_page.page_id),
                    &format!("masks/{}.regions.json", target_page.page_id),
                ],
            )?
            .after(target_pixels * 8, "native masks and automatic protection")?;
        let encoded = masks.0 / 4;
        let (manifest, buffers, _, _) = crate::cmd_masks::load_snapshot_with_buffer_limits(
            &root,
            target_page,
            encoded,
            masks.0 - encoded,
        )?;
        for (i, value) in target_guard.iter_mut().enumerate() {
            if buffers.protected(i) {
                *value = 255;
            }
        }
        Some(manifest.mask_sha256)
    } else {
        None
    };
    if req.mask_sha256 != current_mask {
        return Err(invalid("projection mask binding is stale"));
    }
    let donor_guard = mask(dir, &req.donor_guard, donor_dims, with_target_masks)?;
    let with_masks = with_target_masks.after(donor_pixels, "donor guard")?;
    let donor = native_source(&donor_root, donor_page, with_masks)?;
    let with_donor = with_masks.after(donor.bytes().len() as u64, "canonical donor")?;
    let dst = native_source(&root, target_page, with_donor)?;
    let candidate_len = dst.bytes().len() as u64;
    let with_target = with_donor.after(candidate_len, "canonical target")?;
    let guide_img = decoded(
        &asset_path(dir, &req.guide)?,
        &req.guide.sha256,
        None,
        with_target,
    )?;
    let depth =
        if guide_img.color().bits_per_pixel() / u16::from(guide_img.color().channel_count()) > 8 {
            16
        } else {
            8
        };
    let guide = canonical(guide_img, depth)?;
    let with_guide = with_target.after(guide.bytes().len() as u64, "canonical guide")?;
    with_guide.after(
        candidate_len + target_pixels,
        "candidate and support planes",
    )?;
    let panels = req
        .panels
        .into_iter()
        .map(|p| GuidePanel {
            bounds: p.bounds,
            target: p.target,
            donor: p.donor,
            guide: p.guide,
        })
        .collect::<Vec<_>>();
    let projected = project_guide(GuideInputs {
        target: &dst,
        donor: &donor,
        guide: &guide,
        art: &art,
        target_guard: &target_guard,
        donor_guard: &donor_guard,
        panels: &panels,
    })
    .map_err(|e| invalid(e.to_string()))?;
    drop((dst, donor, guide, art, target_guard, donor_guard));
    let count = projected.support.iter().filter(|v| **v != 0).count();
    let color = match projected.candidate.bit_depth() {
        BitDepth::Rgba8 => ExtendedColorType::Rgba8,
        BitDepth::Rgba16 => ExtendedColorType::Rgba16,
    };
    let candidate = encode(
        projected.candidate.bytes(),
        target_dims,
        color,
        budget.after(
            candidate_len + target_pixels,
            "candidate and support planes",
        )?,
    )?;
    drop(projected.candidate);
    let support = encode(
        &projected.support,
        target_dims,
        ExtendedColorType::L8,
        budget.after(
            candidate.len() as u64 + target_pixels,
            "candidate PNG and support plane",
        )?,
    )?;
    drop(projected.support);
    let prefix = format!("guides/{id}");
    let receipt = json!({
        "schema_version": 1,
        "method": "source-chroma-v1",
        "page_id": target_page.page_id,
        "source_sha256": target_page.canonical_sha256,
        "donor_page_id": donor_page.page_id,
        "donor_source_sha256": donor_page.canonical_sha256,
        "guide_sha256": req.guide.sha256,
        "art_sha256": req.art.sha256,
        "target_guard_sha256": req.target_guard.sha256,
        "donor_guard_sha256": req.donor_guard.sha256,
        "mask_sha256": current_mask,
        "request_sha256": id,
        "width": target_dims.0,
        "height": target_dims.1,
        "registered_panels": panels.len(),
        "candidate_sha256": Sha256Digest::from_bytes(&candidate),
        "candidate_relpath": format!("{prefix}/candidate.png"),
        "support_sha256": Sha256Digest::from_bytes(&support),
        "support_relpath": format!("{prefix}/support.png"),
        "colored_pixels": count,
        "verified_neutral_pixels": projected.verified_neutral_pixels,
        "recovered_donor_mark_pixels": projected.recovered_donor_mark_pixels,
    });
    let artifacts = [
        ("candidate.png", candidate),
        ("support.png", support),
        ("request.json", raw),
        ("receipt.json", serde_json::to_vec_pretty(&receipt)?),
    ];
    let mut writes = Vec::new();
    for (name, data) in artifacts {
        let dest = path(&root, format!("{prefix}/{name}"))?;
        if dest.exists() {
            if Sha256Digest::from_file(&dest)? != Sha256Digest::from_bytes(&data) {
                return Err(invalid("existing projection artifact does not match"));
            }
        } else {
            writes.push((dest, data));
        }
    }
    if !writes.is_empty() {
        fs::create_dir_all(path(&root, &prefix)?)?;
    }
    for (dest, data) in writes {
        bytes(&dest, &data)?;
    }
    Ok(receipt)
}
