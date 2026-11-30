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

fn open_image(path: &Path) -> ColorizerResult<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Linux open(2) flags on the supported x86_64 and AArch64 targets.
        const O_NOFOLLOW: i32 = if cfg!(target_arch = "aarch64") {
            1 << 15
        } else {
            1 << 17
        };
        const O_NONBLOCK: i32 = 0o4000;
        options.custom_flags(O_NOFOLLOW | O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    Ok(options.open(path)?)
}

fn opened_image_matches(file: &File, path: &Path) -> ColorizerResult<bool> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(false);
        }
    }
    #[cfg(target_os = "linux")]
    let resolved = {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?
    };
    // On Windows, ancestor containment uses pathname checks around the open.
    #[cfg(not(target_os = "linux"))]
    let resolved = path.canonicalize()?;
    Ok(resolved == path)
}

fn image(
    dir: &Path,
    path: &RelativeWorkPath,
    expected: &Sha256Digest,
    must_be_sheet: bool,
    limit: usize,
) -> ColorizerResult<CheckedImage> {
    let expected_path = path
        .as_str()
        .split('/')
        .fold(dir.to_path_buf(), |current, part| current.join(part));
    if expected_path.canonicalize()? != expected_path {
        return Err(ColorizerError::InvalidPath(path.to_string()));
    }
    let file = open_image(&expected_path)?;
    if !opened_image_matches(&file, &expected_path)? {
        return Err(ColorizerError::InvalidPath(path.to_string()));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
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
    let decoded = colorizer_io::decode_character_image(&bytes)?;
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
