use super::Result;
use colorizer_ir::{ColorLayer, ColorMode, Project, Sha256Digest, WorkRoot};
use colorizer_ir::{ReviewLedger, ReviewMode, ValidatedCandidate, commit_project};
use colorizer_review::{
    QaPolicy, RenderEvidence, ReviewPass, build_render_evidence, build_review_pack, check_page,
    layer_digest, record_review, review_entry, review_receipt, write_render_evidence,
};
use serde::Serialize;
use serde_json::json;
use std::{fs, path::Path};

pub(super) fn save(path: impl AsRef<Path>, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec(value)?)?;
    Ok(())
}

// The synthetic chapter has one edited monochrome page. Any other pages are colored passthroughs.
pub(super) fn review_edited_page(
    root: &WorkRoot,
    mut project: Project,
    edited_page: usize,
    staging: &Path,
    candidate: Option<&ValidatedCandidate>,
    tint: Option<[u8; 3]>,
) -> Result<(Project, RenderEvidence)> {
    let rev = project.revision + 1;
    project.color_bible_rev = Some(1);
    project.style_lock_rev = Some(1);
    project.scene_context_rev = Some(0);
    let page = &mut project.pages[edited_page];
    page.mask_rev = Some(1);
    page.layer_rev = Some(rev);
    page.rendered_rev = Some(rev);
    page.review_rev = None;
    let id = page.page_id.clone();
    let (w, h) = (page.width, page.height);
    let pixels = (w * h) as usize;
    let labels: Vec<u16> = (0..w * h)
        .map(|i| u16::from(i % w != 0 && i / w != 0))
        .collect();
    let e: Vec<u8> = labels.iter().map(|&label| label as u8 * 255).collect();
    let p = e.iter().map(|&v| 255 - v).collect::<Vec<_>>();
    let zero = vec![0; pixels];
    for (name, values) in [("p", &p), ("e", &e), ("u", &zero), ("a", &e)] {
        image::GrayImage::from_raw(w, h, values.clone())
            .unwrap()
            .save(root.path().join(format!("masks/{name}.png")))?;
    }
    image::ImageBuffer::<image::Luma<u16>, _>::from_raw(w, h, labels.clone())
        .unwrap()
        .save(root.path().join("masks/r.png"))?;
    let mask_hash = colorizer_ir::mask_digest(page, 1, [&p, &e, &zero, &e], &labels, None)?;
    save(
        root.path().join(format!("masks/{id}.json")),
        &json!({
            "schema_version": 1, "page_id": id, "revision": 1, "source_sha256": page.canonical_sha256,
            "width": w, "height": h, "p_relpath": "masks/p.png", "e_relpath": "masks/e.png",
            "u_relpath": "masks/u.png", "a_relpath": "masks/a.png", "r_relpath": "masks/r.png",
            "mask_sha256": mask_hash, "coverage": {"total_pixels": pixels, "protected_pixels": w + h - 1,
            "editable_pixels": (w - 1) * (h - 1), "uncertain_pixels": 0,
            "protected_ratio": f64::from(w + h - 1) / pixels as f64,
            "editable_ratio": f64::from((w - 1) * (h - 1)) / pixels as f64, "uncertain_ratio": 0}
        }),
    )?;
    save(
        root.path().join(format!("masks/{id}.regions.json")),
        &json!({
            "schema_version": 1, "page_id": id, "mask_rev": 1, "mask_sha256": mask_hash,
            "regions": [{"label": 1, "bounds": [1, 1, w - 1, h - 1], "required": true, "resolved": true,
                "srgb": tint.unwrap_or([245, 245, 245])}], "findings": [], "bubble_bounds": [], "text_bounds": []
        }),
    )?;
    for (source, dest) in [
        ("palette.json", "color-bible.json"),
        ("style.json", "style-lock.json"),
    ] {
        fs::copy(staging.join(source), root.path().join(dest))?;
    }
    save(
        root.path().join("scene-context.json"),
        &json!({"revision": 0, "overrides": []}),
    )?;
    let mut layer: ColorLayer = serde_json::from_value(json!({
        "page_id": id, "revision": rev, "mode": if candidate.is_some() { ColorMode::SmoothField } else { ColorMode::RegionFlat },
        "algorithm_version": colorcore_rs::COMPOSE_ALGORITHM_VERSION, "source_sha256": page.canonical_sha256, "mask_rev": 1,
        "palette_rev": 1, "style_rev": 1, "scene_rev": 0, "field_relpath": "layers/field.rgb-f32le",
        "alpha_relpath": "layers/field.alpha", "layer_sha256": Sha256Digest::from_bytes(b"field")
    }))?;
    let render = root.path().join(format!("rendered/{id}.png"));
    let canonical = root.resolve(&page.canonical_relpath)?;
    if let Some(rgb) = tint {
        use colorcore_rs::*;
        let source = CanonicalImage::new(
            w,
            h,
            BitDepth::Rgba8,
            image::open(&canonical)?.to_rgba8().into_raw(),
        )?;
        let masks = MaskBuffers {
            width: w,
            height: h,
            p: p.clone(),
            e: e.clone(),
            u: zero.clone(),
            a: e,
            r: labels,
        };
        let mut colors = RegionColorPlan::default();
        colors.regions.insert(1, RegionColor::from_srgb(rgb));
        let field = build_region_flat_field(&masks, &colors)?;
        let actual = compose_page(
            &source,
            &masks,
            &field,
            &ComposeOptions::default(),
            &CpuComputeKernel,
        )?
        .image;
        if actual.pixel_bytes((w + 1) as usize) == source.pixel_bytes((w + 1) as usize)
            || (0..pixels)
                .any(|i| masks.protected(i) && actual.pixel_bytes(i) != source.pixel_bytes(i))
        {
            return Err("colored fixture failed its editable or protected sample check".into());
        }
        let field_bytes: Vec<_> = field
            .field_linear_rgb
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        fs::write(root.resolve(&layer.field_relpath)?, field_bytes)?;
        fs::write(root.resolve(&layer.alpha_relpath)?, field.alpha)?;
        let output = image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(w, h, actual.bytes().to_vec())
                .ok_or("composed fixture dimensions differ")?,
        );
        if page.has_alpha {
            output.save(&render)?;
        } else {
            output.to_rgb8().save(&render)?;
        }
    } else {
        fs::write(root.resolve(&layer.field_relpath)?, vec![0; pixels * 12])?;
        fs::write(root.resolve(&layer.alpha_relpath)?, zero)?;
        fs::copy(canonical, &render)?;
    }
    layer.layer_sha256 = layer_digest(root, &layer)?;
    save(root.path().join(format!("layers/{id}.json")), &layer)?;
    let mut project = commit_project(root, &project)?;
    let evidence = build_render_evidence(&project, root, &id, "author", vec![], candidate)?;
    write_render_evidence(root, &evidence)?;
    let mut ledger = ReviewLedger {
        schema_version: 1,
        run_id: "fixture-review".into(),
        entries: vec![],
    };
    let policy = QaPolicy::builtin()?;
    for page in &project.pages {
        let qa = check_page(&project, root, &page.page_id, &policy)?;
        if !qa.clears_hard_gates() {
            return Err(
                format!("QA failed on {}: {:?}", page.page_id, qa.hard_gate_failures).into(),
            );
        }
        let pack = build_review_pack(&project, root, &page.page_id, &qa)?;
        for item in &pack.items {
            ledger.entries.push(review_entry(
                &project,
                root,
                &page.page_id,
                &ReviewPass {
                    run_id: "fixture-review",
                    item_id: &item.item_id,
                    mode: ReviewMode::SequentialRolePass,
                    worker_id: None,
                },
            )?);
        }
    }
    record_review(root, &ledger)?;
    let receipt = review_receipt(&project, root)?;
    for page in &mut project.pages {
        page.review_rev = receipt
            .entries
            .iter()
            .find(|row| {
                row.page_id == page.page_id
                    && row.item_id == "full_page"
                    && Some(row.artifact_rev) == page.review_artifact_revision()
            })
            .map(|row| row.artifact_rev);
    }
    Ok((commit_project(root, &project)?, evidence))
}
