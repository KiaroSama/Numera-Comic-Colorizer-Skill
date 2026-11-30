use crate::{cli::Cast, files::*};
use colorizer_ir::{
    ColorizerError, ColorizerResult, RelativeWorkPath, Sha256Digest, cast, load_project_unlocked,
};
use image::{ColorType, ImageFormat};
use serde_json::Value;
use std::{fs::File, io::Read, path::Path};

const MAX_IMAGE_BYTES: usize = 32 << 20;
const MAX_SOURCE_BYTES: usize = 64 << 20;

struct CheckedImage {
    raster: cast::Raster,
    chromatic: bool,
}

fn image(
    dir: &Path,
    path: &RelativeWorkPath,
    expected: &Sha256Digest,
    must_be_sheet: bool,
    limit: usize,
) -> ColorizerResult<CheckedImage> {
    let file = path
        .as_str()
        .split('/')
        .fold(dir.to_path_buf(), |current, part| current.join(part));
    if file.canonicalize()? != file || !file.is_file() {
        return Err(ColorizerError::InvalidPath(path.to_string()));
    }
    let mut bytes = Vec::new();
    File::open(&file)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(ColorizerError::BudgetExhausted("cast image bytes".into()));
    }
    if Sha256Digest::from_bytes(&bytes) != *expected {
        return Err(ColorizerError::DigestMismatch(path.to_string()));
    }
    let extension = match image::guess_format(&bytes).map_err(|error| invalid(error.to_string()))? {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        ImageFormat::Tiff => "tiff",
        _ => {
            return Err(invalid(
                "expected a still PNG, JPEG, WebP or TIFF cast image",
            ));
        }
    };
    if must_be_sheet && extension != "png" {
        return Err(invalid("the registered cast sheet must be an original PNG"));
    }
    let (decoded, digest) = colorizer_io::read_character_image(&file)?;
    if digest != *expected {
        return Err(ColorizerError::DigestMismatch(path.to_string()));
    }
    let mut chromatic = false;
    if must_be_sheet {
        if !matches!(
            decoded.color(),
            ColorType::Rgb8 | ColorType::Rgba8 | ColorType::Rgb16 | ColorType::Rgba16
        ) {
            return Err(invalid("a cast sheet requires an RGB or RGBA PNG"));
        }
        let rgba = decoded.to_rgba16();
        let visible = rgba.pixels().any(|pixel| pixel.0[3] != 0);
        if !visible {
            return Err(invalid("the cast sheet has no visible pixels"));
        }
        chromatic = rgba.pixels().any(|pixel| {
            let [r, g, b, alpha] = pixel.0;
            alpha != 0 && (r != g || r != b)
        });
    }
    Ok(CheckedImage {
        raster: cast::Raster {
            bytes,
            dimensions: [decoded.width(), decoded.height()],
            extension,
        },
        chromatic,
    })
}

fn source_images(dir: &Path, sources: &[cast::Source]) -> ColorizerResult<Vec<cast::Raster>> {
    if !(1..=64).contains(&sources.len()) {
        return Err(invalid("cast evidence needs one to 64 source images"));
    }
    let mut remaining = MAX_SOURCE_BYTES;
    sources
        .iter()
        .map(|source| {
            let checked = image(
                dir,
                &source.path,
                &source.sha256,
                false,
                remaining.min(MAX_IMAGE_BYTES),
            )?;
            remaining -= checked.raster.bytes.len();
            Ok(checked.raster)
        })
        .collect()
}

fn manifest<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> ColorizerResult<(T, std::path::PathBuf)> {
    let file = path.canonicalize()?;
    let dir = file
        .parent()
        .ok_or_else(|| invalid("cast manifest needs a directory"))?;
    Ok((read(&file)?, dir.to_path_buf()))
}

pub(crate) fn run(action: Cast) -> ColorizerResult<Value> {
    let root = open(action.project())?;
    let lock = root.lock()?;
    let project = load_project_unlocked(&root)?;
    match action {
        Cast::Scope { roster, .. } => {
            let project = cast::set_scope(&root, &lock, &project, read(&roster)?)?;
            value(cast::status(&root, &project)?)
        }
        Cast::Plan { manifest: file, .. } => {
            let (input, dir) = manifest::<cast::PlanInput>(&file)?;
            let sources = source_images(&dir, &input.sources)?;
            value(cast::reference_plan(input, &sources)?)
        }
        Cast::Register { sheet, .. } => {
            let (input, dir) = manifest::<cast::Sheet>(&sheet)?;
            let checked = image(
                &dir,
                &input.image.path,
                &input.image.sha256,
                true,
                MAX_IMAGE_BYTES,
            )?;
            if !checked.chromatic && input.achromatic_reason.is_none() {
                return Err(invalid(
                    "a neutral sheet requires a source-backed achromatic_reason",
                ));
            }
            let sources = source_images(&dir, &input.sources)?;
            value(cast::register(
                &root,
                &lock,
                &project,
                input,
                checked.raster,
                &sources,
            )?)
        }
        Cast::ApprovalPacket { .. } => value(cast::approval_packet(&root, &project)?),
        Cast::HumanApprove { receipt, .. } => value(cast::record_decision(
            &root,
            &lock,
            &project,
            read(&receipt)?,
        )?),
        Cast::Status { .. } => value(cast::status(&root, &project)?),
    }
}
