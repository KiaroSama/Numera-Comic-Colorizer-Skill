use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use colorcore_rs::{BitDepth, CanonicalImage};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageId, RelativeWorkPath, Sha256Digest, WorkRoot,
};
use colorizer_vision::still::verified_png as checked_png;
use serde::{Serialize, de::DeserializeOwned};

pub(crate) const METADATA_LIMIT: u64 = 16 * 1024 * 1024;
pub(crate) const PAGE_PIXEL_LIMIT: u64 = 32 << 20;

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

pub(crate) fn digest(path: &Path, limit: u64) -> ColorizerResult<Sha256Digest> {
    Sha256Digest::from_bounded_file(path, limit).map_err(|error| match error {
        ColorizerError::BudgetExhausted(_) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            ColorizerError::BudgetExhausted(format!(
                "{name} must be a file of at most {limit} bytes"
            ))
        }
        other => other,
    })
}

pub(crate) fn read(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let file = File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > max {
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

/// Keep review artifacts readable by both the CLI and the review loader. Pretty
/// encoding is preferred, but a page with many small regions can exhaust the
/// metadata budget on indentation alone.
pub(crate) fn atomic_json(path: &Path, value: &impl Serialize) -> ColorizerResult<()> {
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

pub(crate) fn canonical(
    path: &Path,
    page: &Page,
    expected: &Sha256Digest,
    limit: u64,
) -> ColorizerResult<CanonicalImage> {
    let size = (page.width, page.height);
    let img = checked_png(path, size, expected, limit)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg_review_metadata_writer_roundtrips_at_limit_and_preserves_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ledger.json");
        let mut value = vec!["x".to_owned(), "x".repeat(METADATA_LIMIT as usize - 8)];
        assert_eq!(
            serde_json::to_vec(&value).unwrap().len() as u64,
            METADATA_LIMIT
        );
        atomic_json(&file, &value).unwrap();
        assert_eq!(json::<Vec<String>>(&file).unwrap(), value);
        let saved = fs::read(&file).unwrap();

        value[1].push('x');
        assert!(matches!(
            atomic_json(&file, &value),
            Err(ColorizerError::BudgetExhausted(_))
        ));
        assert_eq!(fs::read(&file).unwrap(), saved);
    }

    #[test]
    fn review_checks_the_bytes_it_decodes_and_rejects_animation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("page.png");
        image::GrayImage::new(4, 4).save(&file).unwrap();
        let digest = Sha256Digest::from_file(&file).unwrap();
        let check = |sha| checked_png(&file, (4, 4), sha, Page::MAX_PNG_BYTES);
        let size = file.metadata().unwrap().len();
        assert!(checked_png(&file, (4, 4), &digest, size).is_ok());
        assert!(matches!(
            checked_png(&file, (4, 4), &digest, size - 1),
            Err(ColorizerError::BudgetExhausted(_))
        ));
        assert!(check(&digest).is_ok());
        image::GrayImage::from_pixel(4, 4, image::Luma([100]))
            .save(&file)
            .unwrap();
        assert!(matches!(
            check(&digest),
            Err(ColorizerError::DigestMismatch(_))
        ));
        let animation = include_bytes!("../../../tests/fixtures/rasters/animated.png");
        fs::write(&file, animation).unwrap();
        assert!(matches!(
            check(&Sha256Digest::from_bytes(animation)),
            Err(ColorizerError::UnsupportedInput(_))
        ));
    }
}
