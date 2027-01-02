use crate::{
    cli::{Device, References},
    files::*,
    pending_materials::BANK,
};
use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const SEARCH_ROUNDS: &str = "references/search-rounds.json";
const MAX_SEARCH_ROUNDS: usize = 3;

#[derive(Serialize, Deserialize)]
struct SearchRound {
    character_id: String,
    state_id: String,
    receipt_id: String,
    completed_utc: String,
    submission_sha256: Sha256Digest,
}

fn search_key(character: &str, state: &str) -> ColorizerResult<(String, String)> {
    Ok((
        PageId::new(character)?.to_string(),
        PageId::new(state)?.to_string(),
    ))
}

fn record_search_round(
    rounds: &mut Vec<SearchRound>,
    (character_id, state_id): (String, String),
    receipt_id: String,
    submission_sha256: Sha256Digest,
) -> ColorizerResult<()> {
    let mut completed = 0;
    let mut replay = false;
    for round in rounds.iter() {
        let same_target = round.character_id == character_id && round.state_id == state_id;
        if same_target {
            completed += 1;
        }
        if round.receipt_id == receipt_id {
            if !same_target {
                return Err(ColorizerError::Conflict(
                    "search round ID already belongs to a different character or state".into(),
                ));
            }
            replay = true;
        }
    }
    if replay {
        return Ok(());
    }
    if completed >= MAX_SEARCH_ROUNDS {
        return Err(ColorizerError::BudgetExhausted(format!(
            "reference search rounds for {character_id}:{state_id}"
        )));
    }
    let completed_utc = utc()?;
    rounds.push(SearchRound {
        character_id,
        state_id,
        receipt_id,
        completed_utc,
        submission_sha256,
    });
    Ok(())
}

pub(crate) fn doctor(device: Device) -> ColorizerResult<Value> {
    let current = std::env::current_dir()?;
    let (_, compute) =
        colorizer_gpu::select_backend(device.into(), colorizer_gpu::MemoryBudget::default())
            .map_err(|e| invalid(e.to_string()))?;
    let metadata = current.metadata()?;
    Ok(
        json!({"ok":true,"executable":std::env::current_exe()?,"working_directory":current,"directory_readonly":metadata.permissions().readonly(),"schema_version":SCHEMA_VERSION,"codecs":["PNG","JPEG","WebP","TIFF","CBZ","CBR","PDF"],"compute":{"backend":compute.backend,"adapter":compute.adapter_name,"fallback_reason":compute.fallback_reason},"network":false}),
    )
}

pub(crate) fn import(
    input: PathBuf,
    out: &Path,
    pdf_dpi: Option<f32>,
    max_pixels: Option<u64>,
    reading_direction: Option<crate::cli::ReadingDirection>,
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
    if let Some(direction) = reading_direction {
        options.reading_direction = direction.into();
        options.reading_direction_explicit = true;
    }
    if let Some(v) = pdf_dpi {
        options.pdf_dpi = v;
    }
    if let Some(v) = max_pixels {
        options.max_pixels_per_page = v;
    }
    value(import_project(&input, &options, &root)?)
}

pub(crate) fn references(action: References) -> ColorizerResult<Value> {
    let project_path = match &action {
        References::CorrespondencePrepare { project, .. }
        | References::CorrespondenceImport { project, .. }
        | References::Discover { project }
        | References::Ingest { project, .. }
        | References::CharacterImport { project, .. } => project,
    };
    let root = open(project_path)?;
    let lock = root.lock()?;
    let p = load_project_unlocked(&root)?;
    let mut bank: ReferenceBankFile = optional(&path(&root, BANK)?)?.unwrap_or_default();
    match action {
        References::CorrespondencePrepare {
            sources,
            page,
            batch,
            batch_size,
            ..
        } => crate::cmd_correspondence::prepare(&root, &p, &sources, page, batch, batch_size),
        References::CorrespondenceImport { proposal, .. } => {
            crate::cmd_correspondence::import(&root, &lock, &p, &mut bank, &proposal)
        }
        References::CharacterImport { manifest, .. } => {
            crate::character_import::import(&root, &lock, &p, &mut bank, &manifest)
        }
        References::Ingest {
            manifest,
            record_search_round,
            search_round_id,
            ..
        } => {
            let explicit = match (record_search_round, search_round_id) {
                (Some(key), Some(id)) => {
                    let (character, state) = key.split_once(':').unwrap_or((&key, "default"));
                    Some((search_key(character, state)?, PageId::new(id)?.to_string()))
                }
                (None, None) => None,
                (None, Some(_)) => {
                    return Err(invalid("--search-round-id requires --record-search-round"));
                }
                (Some(_), None) => {
                    return Err(invalid("--record-search-round requires --search-round-id"));
                }
            };
            let submission = read(&manifest)?;
            let paths = [
                RelativeWorkPath::new(BANK)?,
                RelativeWorkPath::new(SEARCH_ROUNDS)?,
            ];
            if explicit.is_some() {
                with_artifact_transaction(&root, &lock, &paths, || {
                    store_references(&root, &mut bank, submission, explicit, vec![])
                })
            } else {
                store_references(&root, &mut bank, submission, None, vec![])
            }
        }
        References::Discover { .. } => {
            let mut paths = vec![RelativeWorkPath::new(BANK)?];
            let mut pages = Vec::new();
            for page in &p.pages {
                if page.classification != PageClassification::Monochrome {
                    let id = format!("local-{}", page.page_id);
                    let relative = RelativeWorkPath::new(format!("references/{id}.png"))?;
                    paths.push(relative.clone());
                    pages.push((page, id, relative));
                }
            }
            with_artifact_transaction(&root, &lock, &paths, || {
                let (submission, briefs) = discover(&root, &p, pages)?;
                store_references(&root, &mut bank, submission, None, briefs)
            })
        }
    }
}

fn discover(
    root: &WorkRoot,
    project: &Project,
    pages: Vec<(&Page, String, RelativeWorkPath)>,
) -> ColorizerResult<(ReferenceSubmission, Vec<SearchBrief>)> {
    let mut briefs = Vec::new();
    let rounds: Vec<SearchRound> = optional(&path(root, SEARCH_ROUNDS)?)?.unwrap_or_default();
    let mut records = Vec::new();
    let mut seen = BTreeSet::new();
    for (page, id, relative) in pages {
        let img = source(root, page)?;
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
        let payload = colorizer_vision::encode_reference_crop(&img, rect)?;
        let hash = Sha256Digest::from_bytes(&payload);
        // Repeated local artwork is one source of color evidence. Keep the
        // first project page's provenance and do not publish redundant crops.
        if !seen.insert(hash.clone()) {
            continue;
        }
        colorizer_ir::journal::atomic_write(&root.resolve(&relative)?, &payload)?;
        records.push(ReferenceRecord {
            part: None,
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
    if let Some(palette) = crate::cmd_palette::discovery_draft(root, project)? {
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
        let mut counts = BTreeMap::<_, u8>::new();
        for round in rounds {
            let count = counts
                .entry((round.character_id, round.state_id))
                .or_default();
            *count = count.saturating_add(1);
        }
        briefs = build_search_briefs(&unresolved, &counts);
    }
    Ok((
        ReferenceSubmission {
            schema_version: SCHEMA_VERSION,
            records,
        },
        briefs,
    ))
}

fn store_references(
    root: &WorkRoot,
    bank: &mut ReferenceBankFile,
    submission: ReferenceSubmission,
    explicit: Option<((String, String), String)>,
    briefs: Vec<SearchBrief>,
) -> ColorizerResult<Value> {
    let added = ingest_references(root, bank, &submission)?;
    for record in &added {
        if let Some(character) = &record.character_id {
            PageId::new(character.as_str())?;
        }
        if let Some(state) = &record.state_id {
            PageId::new(state.as_str())?;
        }
    }
    if let Some((key, id)) = explicit {
        let mut rounds: Vec<SearchRound> =
            optional(&path(root, SEARCH_ROUNDS)?)?.unwrap_or_default();
        let initial = rounds.len();
        let digest = Sha256Digest::from_bytes(&serde_json::to_vec(&submission)?);
        record_search_round(&mut rounds, key, id, digest)?;
        if rounds.len() != initial {
            crate::files::json(root, SEARCH_ROUNDS, &rounds)?;
        }
    }
    if !added.is_empty() || !path(root, BANK)?.exists() {
        crate::files::json(root, BANK, bank)?;
    }
    Ok(json!({"added":added,"reference_count":bank.records.len(),"search_briefs":briefs}))
}
