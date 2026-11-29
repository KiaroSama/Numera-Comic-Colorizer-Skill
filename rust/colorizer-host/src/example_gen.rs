use crate::{begin_attempt, prepare_jobs, store::*};
use colorizer_ir::*;
use image::{DynamicImage, GrayImage, ImageFormat, Luma, Rgb, RgbImage};
use std::{io::Cursor, path::Path};

pub fn generate_exchange_examples(out_dir: &Path) -> ColorizerResult<()> {
    let root = WorkRoot::create(out_dir)?;
    let source = png(DynamicImage::ImageRgb8(RgbImage::from_fn(4, 4, |x, y| {
        let gray = if x == 0 || y == 0 { 0 } else { 245 };
        Rgb([gray; 3])
    })))?;
    let mask = png(DynamicImage::ImageLuma8(GrayImage::from_fn(
        4,
        4,
        |x, y| Luma([if x == 0 || y == 0 { 0 } else { 255 }]),
    )))?;
    let candidate = png(DynamicImage::ImageRgb8(RgbImage::from_fn(4, 4, |x, y| {
        Rgb(if x == 0 || y == 0 {
            [0; 3]
        } else {
            [220, 150, 105]
        })
    })))?;
    for (name, bytes) in [
        ("originals/page.png", &source),
        ("source/page.png", &source),
        ("masks/editable.png", &mask),
        ("candidates/host-original.png", &candidate),
    ] {
        write_bytes(&path(&root, name)?, bytes, false)?;
    }
    let blank = Sha256Digest::from_bytes(b"example");
    let mut bible = ColorBible {
        schema_version: SCHEMA_VERSION,
        revision: 1,
        locked: true,
        characters: vec![],
        content_sha256: blank.clone(),
    };
    bible.content_sha256 =
        Sha256Digest::from_bytes(&serde_json::to_vec(&(bible.revision, &bible.characters))?);
    let mut style = StyleLock {
        schema_version: SCHEMA_VERSION,
        revision: 1,
        mode: StyleMode::SourceTonePreserving,
        line_preservation: true,
        saturation_range: [0., 1.],
        temperature_bias: 0.,
        shading_policy: "Keep source tone".into(),
        texture_policy: "Keep source texture".into(),
        highlight_policy: "Keep source highlights".into(),
        background_policy: "Keep source geometry".into(),
        calibration_pages: vec![],
        content_sha256: blank,
    };
    style.content_sha256 = style.calculate_digest()?;
    write_json(&out_dir.join("palette.json"), &bible, false)?;
    write_json(&out_dir.join("style.json"), &style, false)?;
    let mut project = Project::new(
        "offline-example",
        SourceSpec {
            kind: SourceKind::SingleImage,
            original_name: "page.png".into(),
            page_count: 1,
            chapter_metadata: None,
        },
        env!("CARGO_PKG_VERSION"),
    )?;
    project.color_bible_rev = Some(1);
    project.style_lock_rev = Some(1);
    let source_hash = Sha256Digest::from_bytes(&source);
    project.pages.push(Page {
        page_id: PageId::new("page-1")?,
        source_order: 0,
        display_name: "Page 1".into(),
        original_relpath: RelativeWorkPath::new("originals/page.png")?,
        original_sha256: source_hash.clone(),
        canonical_relpath: RelativeWorkPath::new("source/page.png")?,
        canonical_sha256: source_hash,
        width: 4,
        height: 4,
        bit_depth: 8,
        has_alpha: false,
        exif_orientation: None,
        icc_policy: "sRGB".into(),
        pdf_transform: None,
        is_spread: false,
        classification: PageClassification::Monochrome,
        color_pixel_ratio: 0.,
        mask_rev: Some(1),
        layer_rev: None,
        rendered_rev: None,
        review_rev: None,
    });
    let project = if path(&root, "project.json")?.is_file() {
        load_project(&root)?
    } else {
        commit_project(&root, &project)?
    };
    let caps = HostCapabilities {
        schema_version: SCHEMA_VERSION,
        tool_identity: "offline fixture".into(),
        model_identity: None,
        observed_utc: "2026-11-28T00:00:00Z".into(),
        schema_evidence: "Local fixture, no external host".into(),
        source_edit: CapabilitySupport::Supported,
        max_references: Some(0),
        native_mask: CapabilitySupport::Unknown,
        output_size_control: CapabilitySupport::Unknown,
        original_retrieval: CapabilitySupport::Supported,
        seed_control: CapabilitySupport::Unknown,
        async_jobs: CapabilitySupport::Unknown,
    };
    let job = prepare_jobs(
        &project,
        &root,
        &caps,
        &bible,
        &style,
        ColorMode::SmoothField,
    )?
    .into_iter()
    .next()
    .ok_or_else(|| ColorizerError::MissingArtifact("example job".into()))?;
    let attempt_file = out_dir.join("attempt.json");
    let attempt: RenderAttempt = match optional_json(&attempt_file)? {
        Some(attempt) => attempt,
        None => begin_attempt(&root, &job.render_job_id, &caps)?,
    };
    let mut outcome = RenderJobResult {
        schema_version: SCHEMA_VERSION,
        render_job_id: job.render_job_id.clone(),
        attempt_id: attempt.attempt_id.clone(),
        outcome: ResultOutcome::OutcomeUnknown,
        artifacts: vec![],
        reported_tool: None,
        reported_model: None,
        declared_transform: None,
        warnings: vec![],
    };
    write_json(&out_dir.join("request.json"), &job, false)?;
    write_json(&attempt_file, &attempt, false)?;
    write_json(&out_dir.join("outcome_unknown.json"), &outcome, false)?;
    outcome.outcome = ResultOutcome::Succeeded;
    outcome.artifacts.push(ResultArtifact {
        relpath: RelativeWorkPath::new("candidates/host-original.png")?,
        role: ArtifactRole::ColorProposal,
        sha256: Some(Sha256Digest::from_bytes(&candidate)),
        width: Some(4),
        height: Some(4),
        format: Some("png".into()),
        is_original: true,
    });
    write_json(&out_dir.join("result.json"), &outcome, false)?;
    write_json(
        &out_dir.join("inputs.json"),
        &serde_json::json!({"files": [
            {"relpath":"work/source/page.png","sha256":Sha256Digest::from_bytes(&source)},
            {"relpath":"work/originals/page.png","sha256":Sha256Digest::from_bytes(&source)},
            {"relpath":"work/masks/editable.png","sha256":Sha256Digest::from_bytes(&mask)},
            {"relpath":"work/candidates/host-original.png","sha256":Sha256Digest::from_bytes(&candidate)},
            {"relpath":"palette.json","sha256":Sha256Digest::from_file(out_dir.join("palette.json"))?}
        ]}),
        false,
    )
}
fn png(image: DynamicImage) -> ColorizerResult<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|e| ColorizerError::Validation(e.to_string()))?;
    Ok(output.into_inner())
}
