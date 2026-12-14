use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use colorcore_rs::{BitDepth, CanonicalImage, MaskBuffers};
use colorizer_ir::{
    ColorizerError, ColorizerResult, MaskSet, Page, PageId, RelativeWorkPath, Sha256Digest,
    WorkRoot,
};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use serde::{Serialize, de::DeserializeOwned};

pub(crate) const METADATA_LIMIT: u64 = 16 * 1024 * 1024;
const PNG_LIMIT: u64 = 256 * 1024 * 1024;
pub(crate) const PIXEL_LIMIT: u64 = 64 * 1024 * 1024;

pub(crate) fn invalid(message: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(message.into())
}

pub(crate) fn path(root: &WorkRoot, relative: impl Into<String>) -> ColorizerResult<PathBuf> {
    root.resolve(&RelativeWorkPath::new(relative)?)
}

pub(crate) fn page<'a>(
    project: &'a colorizer_ir::Project,
    id: &PageId,
) -> ColorizerResult<&'a Page> {
    project
        .pages
        .iter()
        .find(|p| &p.page_id == id)
        .ok_or_else(|| ColorizerError::MissingArtifact(format!("page {id}")))
}

pub(crate) fn read(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > max {
        return Err(ColorizerError::BudgetExhausted("review input size".into()));
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(ColorizerError::BudgetExhausted("review input size".into()));
    }
    Ok(bytes)
}

pub(crate) fn json<T: DeserializeOwned>(path: &Path) -> ColorizerResult<T> {
    Ok(serde_json::from_slice(&read(path, METADATA_LIMIT)?)?)
}

pub(crate) fn atomic_json(path: &Path, value: &impl Serialize) -> ColorizerResult<()> {
    atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

/// Keep review artifacts readable by both the CLI and the review loader. Pretty
/// encoding is preferred, but a page with many small regions can exhaust the
/// metadata budget on indentation alone.
pub(crate) fn write_bounded_json(path: &Path, value: &impl Serialize) -> ColorizerResult<()> {
    atomic_write(path, &bounded_json_bytes(value)?)
}

pub(crate) fn bounded_json_bytes(value: &impl Serialize) -> ColorizerResult<Vec<u8>> {
    #[derive(Default)]
    struct Buffer {
        bytes: Vec<u8>,
        full: bool,
    }
    impl Write for Buffer {
        fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
            if chunk.len() > METADATA_LIMIT as usize - self.bytes.len() {
                self.full = true;
                return Err(io::Error::other("metadata limit"));
            }
            self.bytes.extend_from_slice(chunk);
            Ok(chunk.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Buffer::default();
    if let Err(error) = serde_json::to_writer_pretty(&mut output, value) {
        if !output.full {
            return Err(error.into());
        }
        output.bytes.clear();
        output.full = false;
        if let Err(error) = serde_json::to_writer(&mut output, value) {
            if output.full {
                return Err(ColorizerError::BudgetExhausted(
                    "review metadata exceeds 16 MiB".into(),
                ));
            }
            return Err(error.into());
        }
    }
    Ok(output.bytes)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> ColorizerResult<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .ok_or_else(|| invalid("review path has no parent"))?;
    let (stage, mut file) = loop {
        let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
        let stage = parent.join(format!(".review-{}-{serial}.tmp", std::process::id()));
        match File::create_new(&stage) {
            Ok(file) => break (stage, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&stage, path)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}

pub(crate) fn png(path: &Path, size: (u32, u32)) -> ColorizerResult<DynamicImage> {
    let bytes = read(path, PNG_LIMIT)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(8 * PIXEL_LIMIT);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .map_err(|error| invalid(format!("review PNG: {error}")))?;
    if decoder.dimensions() != size || u64::from(size.0) * u64::from(size.1) > PIXEL_LIMIT {
        return Err(invalid("review PNG dimensions do not match the page"));
    }
    DynamicImage::from_decoder(decoder).map_err(|error| invalid(format!("review PNG: {error}")))
}

pub(crate) fn canonical(path: &Path, page: &Page) -> ColorizerResult<CanonicalImage> {
    let size = (page.width, page.height);
    let img = png(path, size)?;
    let native_depth =
        if img.color().bits_per_pixel() / u16::from(img.color().channel_count()) == 16 {
            16
        } else {
            8
        };
    if native_depth != page.bit_depth {
        return Err(invalid(
            "review PNG bit depth does not match canonical source",
        ));
    }
    let (depth, bytes) = if native_depth == 16 {
        (
            BitDepth::Rgba16,
            img.into_rgba16()
                .into_raw()
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        )
    } else {
        (BitDepth::Rgba8, img.into_rgba8().into_raw())
    };
    CanonicalImage::new(size.0, size.1, depth, bytes).map_err(|e| invalid(e.to_string()))
}

pub(crate) fn mask_buffers(root: &WorkRoot, masks: &MaskSet) -> ColorizerResult<MaskBuffers> {
    let (width, height) = (masks.width, masks.height);
    let read_plane = |p: &RelativeWorkPath| match png(&root.resolve(p)?, (width, height))? {
        DynamicImage::ImageLuma8(img) => Ok(img.into_raw()),
        _ => Err(invalid("protection masks must be grayscale PNG8")),
    };
    let r = match png(&root.resolve(&masks.r_relpath)?, (width, height))? {
        DynamicImage::ImageLuma16(img) => img.into_raw(),
        _ => return Err(invalid("region IDs must be grayscale PNG16")),
    };
    let out = MaskBuffers {
        width,
        height,
        p: read_plane(&masks.p_relpath)?,
        e: read_plane(&masks.e_relpath)?,
        u: read_plane(&masks.u_relpath)?,
        a: read_plane(&masks.a_relpath)?,
        r,
    };
    out.validate().map_err(|error| invalid(error.to_string()))?;
    Ok(out)
}

pub(crate) fn auto_protection(
    root: &WorkRoot,
    page: &Page,
    masks: &MaskSet,
) -> ColorizerResult<Option<Vec<u8>>> {
    let Some(relative) = &masks.auto_p_relpath else {
        return Ok(None);
    };
    let expected = RelativeWorkPath::new(format!(
        "masks/{}-{}-{}-auto-p.png",
        page.page_id, masks.revision, masks.mask_sha256
    ))?;
    if relative != &expected {
        return Err(invalid("mask automatic protection path is stale"));
    }
    match png(&root.resolve(relative)?, (masks.width, masks.height))? {
        DynamicImage::ImageLuma8(img) => Ok(Some(img.into_raw())),
        _ => Err(invalid("automatic protection mask must be grayscale PNG8")),
    }
}

pub(crate) fn ordered_digest(values: &[Sha256Digest]) -> ColorizerResult<Sha256Digest> {
    Ok(Sha256Digest::from_bytes(&serde_json::to_vec(values)?))
}

pub(crate) fn now() -> ColorizerResult<String> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| invalid(e.to_string()))
}

pub(crate) fn timestamp(value: &str) -> ColorizerResult<time::OffsetDateTime> {
    time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
        .map_err(|_| invalid("review timestamp must be RFC 3339"))
        .and_then(|date| {
            if date.offset().is_utc() {
                Ok(date)
            } else {
                Err(invalid("review timestamp must be UTC"))
            }
        })
}
