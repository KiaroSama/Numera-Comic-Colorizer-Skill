use crate::{cli::Guide, files::*};
use colorcore_rs::guide_projection::{GuideInputs, GuidePanel, Landmarks, project_guide};
use colorizer_ir::{ColorizerResult, Page, PageId, RelativeWorkPath, Sha256Digest, WorkRoot};
use image::{DynamicImage, GrayImage, ImageFormat, ImageReader, RgbaImage};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Cursor, Read},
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

fn bounded(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let mut buffer = Vec::new();
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > max {
        return Err(invalid("guide input must be a bounded regular file"));
    }
    file.take(max + 1).read_to_end(&mut buffer)?;
    if buffer.len() as u64 > max {
        return Err(invalid("guide input exceeds its byte budget"));
    }
    Ok(buffer)
}

fn asset_bytes(dir: &Path, input: &FileBinding) -> ColorizerResult<Vec<u8>> {
    let path = dir.join(input.path.as_str()).canonicalize()?;
    if !path.starts_with(dir) {
        return Err(invalid("guide asset escaped the request directory"));
    }
    let bytes = bounded(&path, 128 << 20)?;
    if Sha256Digest::from_bytes(&bytes) != input.sha256 {
        return Err(invalid("guide asset digest mismatch"));
    }
    Ok(bytes)
}

fn asset(dir: &Path, input: &FileBinding) -> ColorizerResult<DynamicImage> {
    let bytes = asset_bytes(dir, input)?;
    let read = || {
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(384 << 20);
        reader.limits(limits);
        reader
    };
    let (w, h) = read()
        .into_dimensions()
        .map_err(|e| invalid(e.to_string()))?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 32 << 20 {
        return Err(invalid("guide image exceeds the pixel budget"));
    }
    colorizer_vision::still::inspect_still(&bytes, ImageFormat::Png)?;
    let mut reader = read();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(384 << 20);
    reader.limits(limits);
    reader.decode().map_err(|e| invalid(e.to_string()))
}
fn mask(dir: &Path, binding: &FileBinding, dims: (u32, u32)) -> ColorizerResult<Vec<u8>> {
    Ok(colorizer_vision::decode_guide_mask(&asset_bytes(dir, binding)?, dims)?.into_raw())
}
fn encode(image: &DynamicImage) -> ColorizerResult<Vec<u8>> {
    let mut b = Cursor::new(Vec::new());
    image
        .write_to(&mut b, ImageFormat::Png)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(b.into_inner())
}
fn png(result: &colorcore_rs::CanonicalImage) -> ColorizerResult<Vec<u8>> {
    let (w, h) = result.dimensions();
    let image = match result.bit_depth() {
        colorcore_rs::BitDepth::Rgba8 => DynamicImage::ImageRgba8(
            RgbaImage::from_raw(w, h, result.bytes().to_owned())
                .ok_or_else(|| invalid("invalid projected image"))?,
        ),
        colorcore_rs::BitDepth::Rgba16 => DynamicImage::ImageRgba16(
            image::ImageBuffer::from_raw(
                w,
                h,
                result
                    .bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect(),
            )
            .ok_or_else(|| invalid("invalid projected image"))?,
        ),
    };
    encode(&image)
}
fn immutable(root: &WorkRoot, name: &str, data: &[u8]) -> ColorizerResult<()> {
    let dest = path(root, name)?;
    if dest.exists() {
        if Sha256Digest::from_file(&dest)? != Sha256Digest::from_bytes(data) {
            return Err(invalid("existing projection artifact does not match"));
        }
        return Ok(());
    }
    bytes(&dest, data)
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
    } = action;
    let request = request.canonicalize()?;
    let dir = request
        .parent()
        .ok_or_else(|| invalid("missing guide request directory"))?;
    let raw = bounded(&request, 1 << 20)?;
    let id = Sha256Digest::from_bytes(&raw);
    let req: Request = serde_json::from_slice(&raw)?;
    if req.schema_version != 1 {
        return Err(invalid("unsupported guide request version"));
    }
    let (donor_root, donor_project) = project(&donor_project)?;
    let donor_page = check_page(
        &donor_project,
        &donor_page,
        &req.donor_page_id,
        &req.donor_source_sha256,
    )?;
    let donor = canonical(source(&donor_root, donor_page)?, donor_page.bit_depth)?;
    let root = open(&target_path)?;
    let _lock = root.lock()?;
    let destination = colorizer_ir::load_project_unlocked(&root)?;
    let target_page = check_page(&destination, &page, &req.page_id, &req.source_sha256)?;
    let native_mask = if target_page.mask_rev.is_some() {
        let (m, buffers, _) = crate::cmd_masks::load(&root, target_page)?;
        Some((m.mask_sha256, buffers))
    } else {
        None
    };
    let current_mask = native_mask.as_ref().map(|(hash, _)| hash);
    if req.mask_sha256.as_ref() != current_mask {
        return Err(invalid("projection mask binding is stale"));
    }
    let dst = canonical(source(&root, target_page)?, target_page.bit_depth)?;
    let guide_img = asset(dir, &req.guide)?;
    let depth =
        if guide_img.color().bits_per_pixel() / u16::from(guide_img.color().channel_count()) > 8 {
            16
        } else {
            8
        };
    let guide = canonical(guide_img, depth)?;
    let art = mask(dir, &req.art, dst.dimensions())?;
    let mut target_guard = mask(dir, &req.target_guard, dst.dimensions())?;
    if let Some((_, native)) = &native_mask {
        for (i, value) in target_guard.iter_mut().enumerate() {
            if native.protected(i) {
                *value = 255;
            }
        }
    }
    let donor_guard = mask(dir, &req.donor_guard, donor.dimensions())?;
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
    let count = projected.support.iter().filter(|v| **v != 0).count();
    let candidate = png(&projected.candidate)?;
    let support = encode(&DynamicImage::ImageLuma8(
        GrayImage::from_raw(dst.width(), dst.height(), projected.support)
            .ok_or_else(|| invalid("invalid projection support"))?,
    ))?;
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
        "width": dst.width(),
        "height": dst.height(),
        "registered_panels": panels.len(),
        "candidate_sha256": Sha256Digest::from_bytes(&candidate),
        "candidate_relpath": format!("{prefix}/candidate.png"),
        "support_sha256": Sha256Digest::from_bytes(&support),
        "support_relpath": format!("{prefix}/support.png"),
        "colored_pixels": count,
        "verified_neutral_pixels": projected.verified_neutral_pixels,
        "recovered_donor_mark_pixels": projected.recovered_donor_mark_pixels,
    });
    fs::create_dir_all(path(&root, &prefix)?)?;
    for (name, data) in [
        ("candidate.png", candidate),
        ("support.png", support),
        ("request.json", raw),
        ("receipt.json", serde_json::to_vec_pretty(&receipt)?),
    ] {
        immutable(&root, &format!("{prefix}/{name}"), &data)?;
    }
    Ok(receipt)
}
