use crate::{
    cmd_mask_tools::checked_regions,
    cmd_masks::{load, write_region_map},
    files::*,
};
use colorcore_rs::{
    CanonicalImage, ComposeOptions, MaskBuffers, linear_to_srgb_u8, relative_luminance,
};
use colorizer_ir::*;
use colorizer_review::{RegionEvidence, RequiredRegion, write_region_evidence};
use image::{ColorType, GrayImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Cursor, Read},
    path::Path,
};

const MAX_SAMPLES: usize = 64;
const MAX_PER_REGION: usize = 8;
const MAX_RGB_DISTANCE: u16 = 442;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    project_id: String,
    page_id: PageId,
    source_sha256: Sha256Digest,
    prior_mask_sha256: Sha256Digest,
    palette_sha256: Sha256Digest,
    cast_approval_sha256: Option<Sha256Digest>,
    guide_request_sha256: Sha256Digest,
    guide_receipt_sha256: Sha256Digest,
    reviewer: String,
    reason: String,
    #[serde(default)]
    leave_unmatched_uncolored: bool,
    samples: Vec<Sample>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    region_label: u16,
    xy: [u32; 2],
    max_rgb_distance: u16,
    swatch: Option<Swatch>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Swatch {
    character_id: String,
    state_id: String,
    swatch_key: String,
}

#[derive(Deserialize, PartialEq, Eq)]
struct ProjectionBinding {
    schema_version: u32,
    page_id: PageId,
    source_sha256: Sha256Digest,
    mask_sha256: Option<Sha256Digest>,
    donor_page_id: PageId,
    donor_source_sha256: Sha256Digest,
}

#[derive(Deserialize)]
struct ProjectionFileBinding {
    sha256: Sha256Digest,
}

#[derive(Deserialize)]
struct ProjectionRequest {
    #[serde(flatten)]
    binding: ProjectionBinding,
    guide: ProjectionFileBinding,
    art: ProjectionFileBinding,
    target_guard: ProjectionFileBinding,
    donor_guard: ProjectionFileBinding,
    panels: Vec<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct ProjectionReceipt {
    #[serde(flatten)]
    binding: ProjectionBinding,
    method: String,
    request_sha256: Sha256Digest,
    width: u32,
    height: u32,
    candidate_relpath: RelativeWorkPath,
    support_relpath: RelativeWorkPath,
    candidate_sha256: Sha256Digest,
    support_sha256: Sha256Digest,
    guide_sha256: Sha256Digest,
    art_sha256: Sha256Digest,
    target_guard_sha256: Sha256Digest,
    donor_guard_sha256: Sha256Digest,
    registered_panels: usize,
}

#[derive(Serialize)]
struct Selection {
    label: u16,
    guide_srgb: [u8; 3],
    matching_srgb: [u8; 3],
    output_srgb: [u8; 3],
    pixel_count: u64,
}

struct Guide {
    pixels: CanonicalImage,
    support: GrayImage,
    source: CanonicalImage,
    ink_floor: f32,
}

impl Guide {
    fn material(&self, masks: &MaskBuffers, index: usize) -> Option<[u8; 3]> {
        if masks.protected(index) || masks.a[index] == 0 || self.support.as_raw()[index] == 0 {
            return None;
        }
        let visible = |image: &CanonicalImage| {
            let pixel = image.pixel_bytes(index);
            match image.bit_depth() {
                colorcore_rs::BitDepth::Rgba8 => pixel[3] != 0,
                colorcore_rs::BitDepth::Rgba16 => pixel[6] != 0 || pixel[7] != 0,
            }
        };
        let source = self.source.linear_rgb(index);
        if !visible(&self.pixels)
            || !visible(&self.source)
            || relative_luminance(source) <= self.ink_floor
        {
            return None;
        }
        let guide = self.pixels.linear_rgb(index);
        // The candidate represents full coverage. Compose applies the native A plane once.
        Some(std::array::from_fn(|channel| {
            if source[channel] == 0.0 {
                255
            } else {
                linear_to_srgb_u8(guide[channel] / source[channel])
            }
        }))
    }
}

fn verified_bytes(
    path: &Path,
    expected: &Sha256Digest,
    limit: u64,
    name: &str,
) -> ColorizerResult<Vec<u8>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid(format!("{name} must be a regular file")));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ColorizerError::BudgetExhausted(name.into()));
    }
    if Sha256Digest::from_bytes(&bytes) != *expected {
        return Err(ColorizerError::DigestMismatch(name.into()));
    }
    Ok(bytes)
}

fn read_projection(
    root: &WorkRoot,
    page: &Page,
    input: &Manifest,
    current: &MaskSet,
) -> ColorizerResult<(ProjectionReceipt, Guide)> {
    let directory = format!("guides/{}", input.guide_request_sha256);
    let receipt_bytes = verified_bytes(
        &path(root, format!("{directory}/receipt.json"))?,
        &input.guide_receipt_sha256,
        64 * 1024,
        "projected guide receipt",
    )?;
    let receipt: ProjectionReceipt = serde_json::from_slice(&receipt_bytes)?;
    let request_bytes = verified_bytes(
        &path(root, format!("{directory}/request.json"))?,
        &input.guide_request_sha256,
        1024 * 1024,
        "projected guide request",
    )?;
    let request: ProjectionRequest = serde_json::from_slice(&request_bytes)?;
    if request.binding != receipt.binding
        || request.binding.schema_version != SCHEMA_VERSION
        || receipt.method != "source-chroma-v1"
        || request.binding.page_id != page.page_id
        || request.binding.source_sha256 != page.canonical_sha256
        || request.binding.mask_sha256.as_ref() != Some(&current.mask_sha256)
        || receipt.request_sha256 != input.guide_request_sha256
        || receipt.guide_sha256 != request.guide.sha256
        || receipt.art_sha256 != request.art.sha256
        || receipt.target_guard_sha256 != request.target_guard.sha256
        || receipt.donor_guard_sha256 != request.donor_guard.sha256
        || receipt.registered_panels != request.panels.len()
        || !(1..=256).contains(&receipt.registered_panels)
        || (receipt.width, receipt.height) != (page.width, page.height)
        || receipt.candidate_relpath.as_str() != format!("{directory}/candidate.png")
        || receipt.support_relpath.as_str() != format!("{directory}/support.png")
    {
        return Err(invalid(
            "projected guide is stale or belongs to a different source",
        ));
    }
    let png = |relative: &RelativeWorkPath, hash: &Sha256Digest, color: ColorType| {
        let n = u64::from(page.width) * u64::from(page.height);
        let limit = n * (u64::from(color.bytes_per_pixel()) + 1) + 1024 * 1024;
        let bytes = verified_bytes(&root.resolve(relative)?, hash, limit, "projected guide PNG")?;
        colorizer_vision::still::inspect_still(&bytes, image::ImageFormat::Png)?;
        let mut reader =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(page.width);
        limits.max_image_height = Some(page.height);
        reader.limits(limits);
        let image = reader
            .decode()
            .map_err(|error| invalid(error.to_string()))?;
        if (image.width(), image.height()) != (page.width, page.height) || image.color() != color {
            return Err(invalid(
                "projected guide PNG geometry or sample layout changed",
            ));
        }
        Ok(image)
    };
    let color = if page.bit_depth > 8 {
        ColorType::Rgba16
    } else {
        ColorType::Rgba8
    };
    let pixels = canonical(
        png(&receipt.candidate_relpath, &receipt.candidate_sha256, color)?,
        page.bit_depth,
    )?;
    let support = verified_bytes(
        &root.resolve(&receipt.support_relpath)?,
        &receipt.support_sha256,
        (u64::from(page.width) * u64::from(page.height) * 2 + 1024 * 1024).min(128 << 20),
        "projected guide support",
    )?;
    let support = colorizer_vision::decode_guide_mask(&support, (page.width, page.height))?;
    Ok((
        receipt,
        Guide {
            pixels,
            support,
            source: canonical(source(root, page)?, page.bit_depth)?,
            ink_floor: ComposeOptions::default().preserve_black_ink_threshold,
        },
    ))
}

fn sample_color(
    sample: &Sample,
    parent: &RequiredRegion,
    material: [u8; 3],
    bible: &ColorBible,
    approved_cast: Option<&cast::ApprovedCast>,
) -> ColorizerResult<[u8; 3]> {
    let existing_identity = (&parent.character_id, &parent.state_id, &parent.swatch_key);
    match (&sample.swatch, existing_identity) {
        (None, (None, None, None)) if approved_cast.is_none() => Ok(material),
        (Some(swatch), (character, state, _))
            if character
                .as_ref()
                .is_none_or(|id| id == &swatch.character_id)
                && state.as_ref().is_none_or(|id| id == &swatch.state_id) =>
        {
            if let Some(cast) = approved_cast {
                cast.sheet_for(&swatch.character_id, &swatch.state_id)?;
            }
            bible
                .characters
                .iter()
                .find(|row| {
                    row.character_id == swatch.character_id && row.state_id == swatch.state_id
                })
                .and_then(|row| row.swatches.get(&swatch.swatch_key))
                .filter(|swatch| swatch.status == ReviewStatus::Approved)
                .map(|swatch| swatch.srgb)
                .ok_or_else(|| invalid("guide sample references an unapproved swatch"))
        }
        _ => Err(invalid(
            "guide sample requires an approved swatch for the existing appearance",
        )),
    }
}

fn rgb_distance(left: [u8; 3], right: [u8; 3]) -> u32 {
    left.into_iter()
        .zip(right)
        .map(|(l, r)| u32::from(l.abs_diff(r)).pow(2))
        .sum()
}

/// Do not assign uncertain pixels to a different material based on sample order.
fn unique_nearest(
    candidates: impl IntoIterator<Item = (u32, usize)>,
) -> ColorizerResult<Option<usize>> {
    let mut best: Option<(u32, usize)> = None;
    let mut tied = false;
    for (distance, number) in candidates {
        match best {
            Some((d, _)) if distance == d => tied = true,
            Some((d, _)) if distance > d => (),
            _ => {
                best = Some((distance, number));
                tied = false;
            }
        }
    }
    if tied {
        return Err(invalid(
            "ambiguous guide color: equally close samples; narrow reviewed distance limits or revise samples",
        ));
    }
    Ok(best.map(|(_, number)| number))
}

fn label_regions(
    input: &Manifest,
    guide: &Guide,
    bible: &ColorBible,
    masks: &mut MaskBuffers,
    old: &BTreeMap<u16, &RequiredRegion>,
    approved_cast: Option<&cast::ApprovedCast>,
) -> ColorizerResult<Vec<Selection>> {
    let mut labels = (1..=u16::MAX).filter(|label| !old.contains_key(label));
    let mut parents: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    let mut colors = BTreeSet::new();
    let mut selections = Vec::with_capacity(input.samples.len());
    let width = masks.width as usize;
    for (number, sample) in input.samples.iter().enumerate() {
        let [x, y] = sample.xy;
        let label = sample.region_label;
        let parent = old
            .get(&label)
            .ok_or_else(|| invalid("guide sample names an unknown native region"))?;
        if x >= masks.width || y >= masks.height || sample.max_rgb_distance > MAX_RGB_DISTANCE {
            return Err(invalid(
                "guide sample coordinates or RGB distance is out of range",
            ));
        }
        let index = y as usize * width + x as usize;
        let matching_srgb = guide
            .material(masks, index)
            .filter(|_| masks.r[index] == label)
            .ok_or_else(|| invalid("guide sample is outside supported, editable source artwork"))?;
        let samples = parents.entry(label).or_default();
        if samples.len() == MAX_PER_REGION || !colors.insert((label, matching_srgb)) {
            return Err(invalid("too many or duplicate guide colors in one region"));
        }
        samples.push(number);
        selections.push(Selection {
            label: labels
                .next()
                .ok_or_else(|| ColorizerError::BudgetExhausted("native region labels".into()))?,
            guide_srgb: guide.pixels.linear_rgb(index).map(linear_to_srgb_u8),
            matching_srgb,
            output_srgb: sample_color(sample, parent, matching_srgb, bible, approved_cast)?,
            pixel_count: 0,
        });
    }
    for index in 0..masks.r.len() {
        let Some(samples) = parents.get(&masks.r[index]) else {
            continue;
        };
        let Some(color) = guide.material(masks, index) else {
            continue;
        };
        let closest = unique_nearest(samples.iter().copied().filter_map(|number| {
            let distance = rgb_distance(color, selections[number].matching_srgb);
            (distance <= u32::from(input.samples[number].max_rgb_distance).pow(2))
                .then_some((distance, number))
        }))?;
        if let Some(number) = closest {
            let selection = &mut selections[number];
            masks.r[index] = selection.label;
            selection.pixel_count += 1;
        }
    }
    Ok(selections)
}

pub(crate) fn run(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    project: &mut Project,
    page_id: &str,
    manifest: &Path,
) -> ColorizerResult<Value> {
    let input: Manifest = read(manifest)?;
    if input.schema_version != SCHEMA_VERSION
        || input.samples.is_empty()
        || input.samples.len() > MAX_SAMPLES
        || input.reviewer.trim().is_empty()
        || input.reviewer.len() > 256
        || input.reason.trim().is_empty()
        || input.reason.len() > 4096
    {
        return Err(invalid(
            "guide colors require a bounded sample list, reviewer and reason",
        ));
    }
    let index = project
        .pages
        .iter()
        .position(|page| page.page_id.as_str() == page_id)
        .ok_or_else(|| invalid("unknown page ID"))?;
    let page = &project.pages[index];
    let (current, mut masks, previous) = load(root, page)?;
    if input.project_id != project.project_id
        || input.page_id != page.page_id
        || input.source_sha256 != page.canonical_sha256
        || input.prior_mask_sha256 != current.mask_sha256
    {
        return Err(invalid(
            "guide color manifest has stale source or mask identity",
        ));
    }
    let bible: ColorBible = read(&path(root, "color-bible.json")?)?;
    if bible.schema_version != SCHEMA_VERSION
        || !bible.locked
        || Some(bible.revision) != project.color_bible_rev
        || bible.content_sha256 != input.palette_sha256
        || bible.content_sha256
            != Sha256Digest::from_bytes(&serde_json::to_vec(&(bible.revision, &bible.characters))?)
    {
        return Err(invalid(
            "guide colors require the current digest-verified locked palette",
        ));
    }
    if bible
        .characters
        .iter()
        .flat_map(|row| &row.anchors)
        .any(|anchor| {
            anchor
                .scope
                .as_ref()
                .is_some_and(|scope| scope.page_id == page.page_id)
        })
    {
        return Err(invalid(
            "guide colors cannot replace a revision with source-scoped palette anchors",
        ));
    }
    let approved = cast::approved_cast(root, project)?;
    if approved.as_ref().map(cast::ApprovedCast::packet_sha256)
        != input.cast_approval_sha256.as_ref()
    {
        return Err(invalid("guide color manifest has stale cast approval"));
    }
    if let Some(cast) = &approved {
        cast.validate_palette(&bible)?;
    }

    let (projection, guide) = read_projection(root, page, &input, &current)?;
    let old = checked_regions(&previous, &colorizer_vision::region_census(&masks)?)?;
    let selections = label_regions(&input, &guide, &bible, &mut masks, &old, approved.as_ref())?;
    let selected_parents: BTreeSet<_> = input
        .samples
        .iter()
        .map(|sample| sample.region_label)
        .collect();
    let selected: BTreeMap<_, _> = selections
        .iter()
        .zip(&input.samples)
        .map(|(selection, sample)| (selection.label, (selection, sample)))
        .collect();
    let mut rows = Vec::new();
    for region in colorizer_vision::region_census(&masks)? {
        let label = region.id;
        let bounds = region.bounds;
        let mut row = if let Some((selection, sample)) = selected.get(&label) {
            RequiredRegion {
                label,
                bounds,
                required: true,
                resolved: true,
                character_id: sample.swatch.as_ref().map(|s| s.character_id.clone()),
                state_id: sample.swatch.as_ref().map(|s| s.state_id.clone()),
                swatch_key: sample.swatch.as_ref().map(|s| s.swatch_key.clone()),
                srgb: Some(selection.output_srgb),
            }
        } else {
            let mut row = (*old
                .get(&label)
                .ok_or_else(|| invalid("unknown region after guide colors"))?)
            .clone();
            if selected_parents.contains(&label) && !row.resolved && input.leave_unmatched_uncolored
            {
                row.required = false;
            }
            row
        };
        row.bounds = bounds;
        rows.push(row);
    }
    let id = page.page_id.clone();
    let revision = current
        .revision
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("mask revisions".into()))?;
    let mask_path = format!("masks/{id}.json");
    let receipt_path = format!("masks/{id}-{revision}.guide-colors.json");
    let paths = [
        RelativeWorkPath::new(&mask_path)?,
        RelativeWorkPath::new(format!("masks/{id}.regions.json"))?,
        RelativeWorkPath::new(format!("regions/{id}.json"))?,
        RelativeWorkPath::new(&receipt_path)?,
    ];
    with_mask_artifact_transaction(root, lock, &paths, &[(id.clone(), revision)], || {
        let (next, _, map) = colorizer_vision::apply_label_revision(
            &mut project.pages[index],
            &current,
            masks,
            root,
        )?;
        let evidence = RegionEvidence {
            schema_version: SCHEMA_VERSION,
            page_id: id,
            mask_rev: next.revision,
            mask_sha256: Some(next.mask_sha256.clone()),
            regions: rows,
            findings: map.findings.clone(),
            bubble_bounds: previous.bubble_bounds,
            text_bounds: previous.text_bounds,
        };
        let receipt = json!({
            "schema_version":SCHEMA_VERSION,"review":input,"matching_space":"native-material-srgb",
            "mask_rev":next.revision,"mask_sha256":next.mask_sha256,
            "candidate_sha256":projection.candidate_sha256,"support_sha256":projection.support_sha256,
            "samples":selections,
        });
        json(root, mask_path, &next)?;
        write_region_evidence(root, &evidence)?;
        write_region_map(root, &next, &map)?;
        json(root, &receipt_path, &receipt)?;
        project.status = ProjectStatus::InProgress;
        commit_project_with_lock(root, project, lock)?;
        Ok(
            json!({"masks":next,"regions":evidence,"receipt_relpath":receipt_path,"receipt":receipt}),
        )
    })
}

#[cfg(test)]
mod guide_color_ties {
    use super::*;

    #[test]
    fn rejects_equal_nearest_eligible_samples() {
        assert!(unique_nearest([(100, 0), (100, 1)]).is_err());
        assert!(unique_nearest([(100, 1), (100, 0)]).is_err());
    }

    #[test]
    fn accepts_unique_minimum_even_after_farther_tie() {
        assert_eq!(
            unique_nearest([(100, 0), (100, 1), (25, 2)]).unwrap(),
            Some(2)
        );
        assert_eq!(
            unique_nearest([(25, 2), (100, 0), (100, 1)]).unwrap(),
            Some(2)
        );
        assert_eq!(unique_nearest([]).unwrap(), None);
    }
}
