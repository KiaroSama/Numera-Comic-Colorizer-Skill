pub(crate) use colorizer_ir::journal::atomic_write as bytes;
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, Project, RelativeWorkPath, Sha256Digest, WorkRoot,
    load_project,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub(crate) fn invalid(s: impl Into<String>) -> ColorizerError {
    ColorizerError::Validation(s.into())
}

pub(crate) fn open(path: &Path) -> ColorizerResult<WorkRoot> {
    if path.file_name().is_some_and(|n| n == "project.json") {
        let parent = path
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "work"))
            .ok_or_else(|| invalid("expected <directory>/work/project.json"))?;
        WorkRoot::open(
            parent
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new(".")),
        )
    } else if path.file_name().is_some_and(|n| n == "work") && path.join("project.json").is_file() {
        WorkRoot::open(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new(".")),
        )
    } else {
        WorkRoot::open(path)
    }
}
pub(crate) fn project(path: &Path) -> ColorizerResult<(WorkRoot, Project)> {
    let root = open(path)?;
    let p = load_project(&root)?;
    Ok((root, p))
}
pub(crate) fn path(root: &WorkRoot, name: impl Into<String>) -> ColorizerResult<PathBuf> {
    root.resolve(&RelativeWorkPath::new(name)?)
}
pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> ColorizerResult<T> {
    Ok(serde_json::from_slice(&read_json_bytes(path)?)?)
}

const JSON_BYTE_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn read_json_bytes(path: &Path) -> ColorizerResult<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(JSON_BYTE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    check_json_bytes(bytes)
}

pub(crate) fn bounded_json_bytes<T: Serialize>(value: &T) -> ColorizerResult<Vec<u8>> {
    check_json_bytes(serde_json::to_vec_pretty(value)?)
}

fn check_json_bytes(bytes: Vec<u8>) -> ColorizerResult<Vec<u8>> {
    if bytes.len() > JSON_BYTE_LIMIT {
        return Err(ColorizerError::BudgetExhausted(
            "JSON manifest bytes".into(),
        ));
    }
    Ok(bytes)
}
pub(crate) fn optional<T: DeserializeOwned>(path: &Path) -> ColorizerResult<Option<T>> {
    match read(path) {
        Ok(v) => Ok(Some(v)),
        Err(ColorizerError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(crate) fn json<T: Serialize>(
    root: &WorkRoot,
    name: impl Into<String>,
    value: &T,
) -> ColorizerResult<()> {
    bytes(&path(root, name)?, &bounded_json_bytes(value)?)
}
pub(crate) fn value<T: Serialize>(t: T) -> ColorizerResult<serde_json::Value> {
    Ok(serde_json::to_value(t)?)
}
pub(crate) fn source(root: &WorkRoot, p: &Page) -> ColorizerResult<image::DynamicImage> {
    let path = root.resolve(&p.canonical_relpath)?;
    if Sha256Digest::from_file(&path)? != p.canonical_sha256 {
        return Err(ColorizerError::DigestMismatch(
            p.canonical_relpath.to_string(),
        ));
    }
    let mut reader = image::ImageReader::with_format(
        std::io::BufReader::new(File::open(path)?),
        image::ImageFormat::Png,
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(p.width);
    limits.max_image_height = Some(p.height);
    reader.limits(limits);
    let src = reader.decode().map_err(|e| invalid(e.to_string()))?;
    if (src.width(), src.height()) != (p.width, p.height) {
        return Err(invalid("canonical image dimensions changed"));
    }
    Ok(src)
}
pub(crate) fn canonical(
    img: image::DynamicImage,
    depth: u8,
) -> ColorizerResult<colorcore_rs::CanonicalImage> {
    use colorcore_rs::{BitDepth, CanonicalImage};
    let (w, h) = (img.width(), img.height());
    let (bit_depth, bytes) = if depth > 8 {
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
    CanonicalImage::new(w, h, bit_depth, bytes).map_err(|e| invalid(e.to_string()))
}
pub(crate) fn utc() -> ColorizerResult<String> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| invalid(e.to_string()))
}
pub(crate) fn pages<'a>(p: &'a Project, id: Option<&str>) -> ColorizerResult<Vec<&'a Page>> {
    let items: Vec<_> = p
        .pages
        .iter()
        .filter(|p| id.is_none_or(|id| p.page_id.as_str() == id))
        .collect();
    if items.is_empty() && id.is_some() {
        return Err(invalid("unknown page ID"));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::bytes;
    use colorizer_ir::ColorizerResult;
    use std::fs;

    #[test]
    fn a_reused_process_id_cannot_block_or_overwrite_an_earlier_file() -> ColorizerResult<()> {
        let dir = tempfile::tempdir()?;
        let plan = dir.path().join("plan.json");
        let earlier = plan.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&earlier, b"keep me")?;

        for data in [b"first plan", b"next round"] {
            bytes(&plan, data)?;
            assert_eq!(fs::read(&plan)?, data);
            assert_eq!(fs::read(&earlier)?, b"keep me");
        }
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn failed_publication_removes_only_its_own_staging_file() -> ColorizerResult<()> {
        let dir = tempfile::tempdir()?;
        let occupied = dir.path().join("merged.json");
        fs::create_dir(&occupied)?;
        let note = occupied.join("note");
        fs::write(&note, b"independent")?;

        assert!(bytes(&occupied, b"result").is_err());
        assert_eq!(fs::read(&note)?, b"independent");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        bytes(&dir.path().join("valid.json"), b"result")?;
        assert_eq!(fs::read(dir.path().join("valid.json"))?, b"result");
        Ok(())
    }
}
