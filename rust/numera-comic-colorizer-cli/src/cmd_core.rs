use crate::{cli::References, files::*};
use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) fn doctor() -> ColorizerResult<Value> {
    let current = std::env::current_dir()?;
    let (_, gpu) = colorizer_gpu::select_backend(
        colorizer_gpu::DevicePreference::Auto,
        colorizer_gpu::MemoryBudget::default(),
    )
    .map_err(|e| invalid(e.to_string()))?;
    let metadata = current.metadata()?;
    Ok(
        json!({"ok":true,"executable":std::env::current_exe()?,"working_directory":current,"directory_readonly":metadata.permissions().readonly(),"schema_version":SCHEMA_VERSION,"codecs":["PNG","JPEG","WebP","TIFF","CBZ","CBR","PDF"],"compute":{"backend":gpu.backend,"adapter":gpu.adapter_name,"fallback_reason":gpu.fallback_reason},"network":false}),
    )
}

pub(crate) fn import(
    input: PathBuf,
    out: &Path,
    pdf_dpi: Option<f32>,
    max_pixels: Option<u64>,
) -> ColorizerResult<Value> {
    let input = if input.is_dir() {
        InputSpec::Folder(input)
    } else {
        match input
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("cbz") => InputSpec::Cbz(input),
            Some("cbr") => InputSpec::Cbr(input),
            Some("pdf") => InputSpec::Pdf(input),
            Some("png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff") => InputSpec::SingleImage(input),
            _ => {
                return Err(ColorizerError::UnsupportedInput(
                    "expected a supported comic archive, PDF, image or folder".into(),
                ));
            }
        }
    };
    let root = WorkRoot::create(out)?;
    let mut options = ImportOptions::default();
    if let Some(v) = pdf_dpi {
        options.pdf_dpi = v;
    }
    if let Some(v) = max_pixels {
        options.max_pixels_per_page = v;
    }
    let mut p = import_project(&input, &options, &root)?;
    for page in &mut p.pages {
        let (class, evidence) = colorizer_vision::classify_page_image(&source(&root, page)?);
        page.classification = class;
        page.color_pixel_ratio = evidence.color_pixel_ratio;
    }
    value(commit_project(&root, &p)?)
}

pub(crate) fn references(action: References) -> ColorizerResult<Value> {
    let project_path = match &action {
        References::Discover { project } | References::Ingest { project, .. } => project,
    };
    let (root, p) = project(project_path)?;
    let _lock = root.lock()?;
    let mut bank: ReferenceBankFile =
        optional(&path(&root, "references/bank.json")?)?.unwrap_or_default();
    let mut briefs = Vec::new();
    let submission = match action {
        References::Ingest { manifest, .. } => read(&manifest)?,
        References::Discover { .. } => {
            let mut records = Vec::new();
            for page in &p.pages {
                if page.classification == PageClassification::Monochrome {
                    continue;
                }
                let img = source(&root, page)?;
                let (_, evidence) = colorizer_vision::classify_page_image(&img);
                let mut bounds = None;
                for (x, y, pixel) in evidence.colored_mask.enumerate_pixels() {
                    if pixel.0[0] == 0 {
                        continue;
                    }
                    let [left, top, right, bottom] = bounds.unwrap_or([x, y, x, y]);
                    bounds = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
                }
                let Some([x, y, right, bottom]) = bounds else {
                    continue;
                };
                let rect = [x, y, right - x + 1, bottom - y + 1];
                let id = format!("local-{}", page.page_id);
                let relative = RelativeWorkPath::new(format!("references/{id}.png"))?;
                let hash =
                    colorizer_vision::extract_reference_crop(&img, rect, root.resolve(&relative)?)?;
                records.push(ReferenceRecord {
                    ref_id: id,
                    local_relpath: relative,
                    sha256: hash,
                    source_type: ReferenceSourceType::LocalColoredPage,
                    priority: 1,
                    source_page_url: None,
                    image_url_sanitized: None,
                    retrieved_utc: utc()?,
                    attribution: Some(page.display_name.clone()),
                    crop_rect: Some(rect),
                    series_edition: None,
                    character_id: None,
                    state_id: None,
                    lighting_note: None,
                    status: ReviewStatus::Approved,
                });
            }
            if let Some(palette) = optional::<ColorBible>(&path(&root, "color-bible.json")?)? {
                let unresolved: Vec<_> = palette
                    .characters
                    .into_iter()
                    .filter(|c| {
                        c.swatches
                            .values()
                            .any(|s| s.status != ReviewStatus::Approved)
                    })
                    .map(|c| (c.character_id, c.state_id))
                    .collect();
                let rounds =
                    optional(&path(&root, "references/search-rounds.json")?)?.unwrap_or_default();
                briefs = build_search_briefs(&unresolved, &rounds);
            }
            ReferenceSubmission {
                schema_version: SCHEMA_VERSION,
                records,
            }
        }
    };
    let added = ingest_references(&root, &mut bank, &submission)?;
    crate::files::json(&root, "references/bank.json", &bank)?;
    Ok(json!({"added":added,"reference_count":bank.records.len(),"search_briefs":briefs}))
}
