use std::{collections::BTreeMap, fs, io::Cursor};

use colorcore_rs::CanonicalImage;
use colorizer_ir::{
    ColorizerError, ColorizerResult, DefectFinding, Page, PageId, Project, QaReport,
    RelativeWorkPath, Sha256Digest, WorkRoot,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage, imageops};
use serde::{Deserialize, Serialize};

use crate::{
    evidence::Current,
    files::{self, invalid, path},
    qa,
};

const FULL_PAGE_FILES: [&str; 4] = [
    "comparison.png",
    "mask-overlay.png",
    "difference.png",
    "swatches.png",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewPack {
    pub schema_version: u32,
    pub page_id: PageId,
    pub source_sha256: Sha256Digest,
    pub rendered_sha256: Sha256Digest,
    pub items: Vec<ReviewItem>,
    pub files: BTreeMap<String, Sha256Digest>,
    pub review_pack_sha256: Sha256Digest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewItem {
    pub item_id: String,
    pub bounds: [u32; 4],
    pub files: Vec<String>,
}

pub fn build_review_pack(
    project: &Project,
    root: &WorkRoot,
    page_id: &PageId,
    qa: &QaReport,
) -> ColorizerResult<ReviewPack> {
    let _lock = root.lock()?;
    let page = files::page(project, page_id)?;
    let (report, policy) = qa::review_report(project, root, page, None)?;
    if &report != qa {
        return Err(invalid("review pack must use the current QA report"));
    }
    write_pack(project, root, page, qa, policy.as_ref())
}

fn crop_files(id: &str) -> [String; 2] {
    [format!("{id}.png"), format!("{id}-2x.png")]
}

fn flags(qa: &QaReport) -> ColorizerResult<Vec<(String, &DefectFinding)>> {
    let flags: Vec<_> = qa
        .hard_gate_failures
        .iter()
        .chain(&qa.measured_findings)
        .collect();
    if flags.len() > 2048 {
        return Err(ColorizerError::BudgetExhausted("review crop count".into()));
    }
    let mut unique = Vec::new();
    for (index, &flag) in flags.iter().enumerate() {
        if !flags[..index].contains(&flag) {
            unique.push((format!("flag-{:04}", index + 1), flag));
        }
    }
    Ok(unique)
}

pub(crate) fn artifact_paths(qa: &QaReport) -> ColorizerResult<Vec<RelativeWorkPath>> {
    let dir = format!("review/{}", qa.page_id);
    let mut names: Vec<_> = FULL_PAGE_FILES.map(str::to_owned).into();
    names.push("pack.json".into());
    names.extend(crop_files("protected-boundary"));
    for (id, _) in flags(qa)? {
        names.extend(crop_files(&id));
    }
    names
        .into_iter()
        .map(|name| RelativeWorkPath::new(format!("{dir}/{name}")))
        .collect()
}

pub(crate) fn write_pack(
    project: &Project,
    root: &WorkRoot,
    page: &Page,
    qa: &QaReport,
    policy: Option<&Sha256Digest>,
) -> ColorizerResult<ReviewPack> {
    let page_id = &page.page_id;
    let current = Current::load(project, root, page)?;
    let mut pack = expected_pack(root, page, &current, qa, true)?;
    pack.review_pack_sha256 = pack.digest(policy)?;
    files::atomic_json(&path(root, format!("review/{page_id}/pack.json"))?, &pack)?;
    Ok(pack)
}

pub(crate) fn current_pack(
    root: &WorkRoot,
    page: &Page,
    current: &Current,
    qa: &QaReport,
    policy: Option<&Sha256Digest>,
) -> ColorizerResult<ReviewPack> {
    let stored: ReviewPack =
        files::json(&path(root, format!("review/{}/pack.json", page.page_id))?)?;
    let mut expected = expected_pack(root, page, current, qa, false)?;
    expected.review_pack_sha256 = expected.digest(policy)?;
    if stored != expected {
        return Err(ColorizerError::DigestMismatch(format!(
            "review pack for {}",
            page.page_id
        )));
    }
    Ok(stored)
}

impl ReviewPack {
    fn digest(&self, policy: Option<&Sha256Digest>) -> ColorizerResult<Sha256Digest> {
        let visual = Sha256Digest::from_bytes(&serde_json::to_vec(&(
            self.schema_version,
            &self.page_id,
            &self.source_sha256,
            &self.rendered_sha256,
            &self.items,
            &self.files,
        ))?);
        // Built-in checks keep the original digest. A custom policy is
        // part of the reviewed evidence even when every crop is identical.
        match policy {
            None => Ok(visual),
            Some(digest) => files::ordered_digest(&[visual, digest.clone()]),
        }
    }
}

fn expected_pack(
    root: &WorkRoot,
    page: &Page,
    current: &Current,
    qa: &QaReport,
    write: bool,
) -> ColorizerResult<ReviewPack> {
    let (width, height) = (page.width, page.height);
    let rendered_sha256 = current
        .edit
        .as_ref()
        .map_or(&page.canonical_sha256, |edit| &edit.rendered_sha256);
    if rendered_sha256 != &qa.rendered_sha256 {
        return Err(ColorizerError::DigestMismatch("review pack render".into()));
    }
    let max_pixels = files::PIXEL_LIMIT / 2;
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(ColorizerError::BudgetExhausted(
            "full-page comparison pixel count".into(),
        ));
    }
    let dir = format!("review/{}", page.page_id);
    if write {
        fs::create_dir_all(path(root, &dir)?)?;
    }
    let source = display(&current.source)?;
    let output = display(&current.output)?;
    let mut files = BTreeMap::new();
    let mut save = |name: &str, image: RgbaImage| -> ColorizerResult<()> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| invalid(e.to_string()))?;
        let bytes = out.into_inner();
        let file = path(root, format!("{dir}/{name}"))?;
        let expected = Sha256Digest::from_bytes(&bytes);
        if write {
            crate::files::atomic_write(&file, &bytes)?;
        } else if Sha256Digest::from_file(file)? != expected {
            return Err(ColorizerError::DigestMismatch(format!(
                "review image {name}"
            )));
        }
        files.insert(name.to_owned(), expected);
        Ok(())
    };
    save("comparison.png", beside(&source, &output))?;
    save("mask-overlay.png", overlay(&source, current))?;
    save(
        "difference.png",
        difference(&current.source, &current.output),
    )?;
    save("swatches.png", swatches(current))?;
    let mut items = vec![ReviewItem {
        item_id: "full_page".into(),
        bounds: [0, 0, width, height],
        files: FULL_PAGE_FILES.map(str::to_owned).into(),
    }];
    let mut add_crop = |id: String, bounds: [u32; 4], required: bool| -> ColorizerResult<()> {
        let [x, y, w, h] = bounds;
        let a = imageops::crop_imm(&source, x, y, w, h).to_image();
        let b = imageops::crop_imm(&output, x, y, w, h).to_image();
        let joined = beside(&a, &b);
        let [native, zoom] = crop_files(&id);
        save(&native, joined.clone())?;
        save(
            &zoom,
            imageops::resize(
                &joined,
                joined.width() * 2,
                joined.height() * 2,
                imageops::FilterType::Nearest,
            ),
        )?;
        if required {
            items.push(ReviewItem {
                item_id: id,
                bounds,
                files: vec![native, zoom],
            });
        } else {
            items[0].files.extend([native, zoom]);
        }
        Ok(())
    };
    if let Some(edit) = &current.edit {
        let masks = &edit.masks;
        let width = width as usize;
        if let Some(i) = (0..masks.r.len()).find(|&i| {
            (i % width + 1 < width && masks.protected(i) != masks.protected(i + 1))
                || (i + width < masks.r.len() && masks.protected(i) != masks.protected(i + width))
        }) {
            add_crop(
                "protected-boundary".into(),
                around((i % width) as u32, (i / width) as u32, page),
                false,
            )?;
        }
    }
    for (id, flag) in flags(qa)? {
        add_crop(id, flag_bounds(flag, page, current), true)?;
    }
    Ok(ReviewPack {
        schema_version: 1,
        page_id: page.page_id.clone(),
        source_sha256: page.canonical_sha256.clone(),
        rendered_sha256: rendered_sha256.clone(),
        items,
        files,
        review_pack_sha256: Sha256Digest::from_bytes(b"review pack without digest"),
    })
}

fn flag_bounds(flag: &DefectFinding, page: &Page, current: &Current) -> [u32; 4] {
    let selected = flag
        .region_id
        .as_ref()
        .and_then(|id| id.as_str().parse::<u16>().ok())
        .and_then(|label| {
            current
                .edit
                .as_ref()?
                .regions
                .regions
                .iter()
                .find(|r| r.label == label)
        });
    if let Some(region) = selected {
        let [x, y, w, h] = region.bounds;
        return around(x + w / 2, y + h / 2, page);
    }
    if flag.code == colorizer_ir::DefectCode::ProtectedPixelChanged
        && let Some(edit) = &current.edit
        && let Some(i) = (0..edit.masks.r.len()).find(|&i| {
            edit.masks.protected(i)
                && current.source.pixel_bytes(i) != current.output.pixel_bytes(i)
        })
    {
        let width = page.width as usize;
        return around((i % width) as u32, (i / width) as u32, page);
    }
    around(page.width / 2, page.height / 2, page)
}

fn around(x: u32, y: u32, page: &Page) -> [u32; 4] {
    let w = page.width.min(96);
    let h = page.height.min(96);
    [
        x.saturating_sub(w / 2).min(page.width - w),
        y.saturating_sub(h / 2).min(page.height - h),
        w,
        h,
    ]
}

fn display(img: &CanonicalImage) -> ColorizerResult<RgbaImage> {
    let bytes = match img.bit_depth() {
        colorcore_rs::BitDepth::Rgba8 => img.bytes().to_vec(),
        colorcore_rs::BitDepth::Rgba16 => img
            .bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| p[1])
            .collect(),
    };
    RgbaImage::from_raw(img.width(), img.height(), bytes)
        .ok_or_else(|| invalid("invalid comparison image"))
}

fn beside(a: &RgbaImage, b: &RgbaImage) -> RgbaImage {
    let mut image = RgbaImage::new(a.width() + b.width(), a.height());
    imageops::replace(&mut image, a, 0, 0);
    imageops::replace(&mut image, b, i64::from(a.width()), 0);
    image
}

fn overlay(source: &RgbaImage, current: &Current) -> RgbaImage {
    let Some(edit) = &current.edit else {
        return source.clone();
    };
    let masks = &edit.masks;
    let mut image = source.clone();
    for (i, pixel) in image.pixels_mut().enumerate() {
        let tint: [u8; 3] = if masks.p[i] != 0 {
            [220, 32, 48]
        } else if masks.u[i] != 0 {
            [235, 175, 20]
        } else if masks.e[i] != 0 {
            [35, 178, 86]
        } else {
            continue;
        };
        for c in 0..3 {
            pixel[c] = ((u16::from(pixel[c]) + u16::from(tint[c])) / 2) as u8;
        }
    }
    image
}

fn difference(source: &CanonicalImage, output: &CanonicalImage) -> RgbaImage {
    let mut diff = RgbaImage::new(source.width(), source.height());
    for (i, pixel) in diff.pixels_mut().enumerate() {
        let a = source.pixel_bytes(i);
        let b = output.pixel_bytes(i);
        let max = if a.len() == 4 {
            a.iter()
                .zip(b)
                .map(|(a, b)| a.abs_diff(*b).saturating_mul(6))
                .max()
                .unwrap_or_default()
        } else {
            a.as_chunks::<2>()
                .0
                .iter()
                .zip(b.as_chunks::<2>().0.iter())
                .map(|(a, b)| {
                    let delta =
                        u16::from_le_bytes([a[0], a[1]]).abs_diff(u16::from_le_bytes([b[0], b[1]]));
                    if delta == 0 {
                        0
                    } else {
                        (u32::from(delta) * 6).div_ceil(257).min(255) as u8
                    }
                })
                .max()
                .unwrap_or_default()
        };
        *pixel = Rgba([max, max, max, 255]);
    }
    diff
}

fn swatches(current: &Current) -> RgbaImage {
    let values: Vec<_> = current
        .edit
        .iter()
        .flat_map(|edit| edit.scoped_character_states())
        .flat_map(|row| row.swatches.values())
        .map(|swatch| swatch.srgb)
        .take(256)
        .collect();
    let width = values.len().max(1) as u32 * 24;
    RgbaImage::from_fn(width, 24, |x, _| {
        let [r, g, b] = values.get((x / 24) as usize).copied().unwrap_or([125; 3]);
        Rgba([r, g, b, 255])
    })
}
