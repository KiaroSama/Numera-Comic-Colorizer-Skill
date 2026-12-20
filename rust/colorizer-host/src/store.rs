use colorizer_ir::{ColorizerError, ColorizerResult, RelativeWorkPath, WorkRoot};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
pub fn path(root: &WorkRoot, name: impl Into<String>) -> ColorizerResult<PathBuf> {
    root.resolve(&RelativeWorkPath::new(name)?)
}
pub fn read_bounded(path: &Path, max: u64) -> ColorizerResult<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > max {
        return Err(ColorizerError::Validation(
            "expected a bounded regular file".into(),
        ));
    }
    let len = usize::try_from(info.len())
        .map_err(|_| ColorizerError::BudgetExhausted("host file bytes".into()))?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(ColorizerError::Validation(
            "file exceeded size limit".into(),
        ));
    }
    Ok(bytes)
}
pub fn read_json<T: DeserializeOwned>(path: &Path) -> ColorizerResult<T> {
    Ok(serde_json::from_slice(&read_bounded(
        path,
        16 * 1024 * 1024,
    )?)?)
}
pub fn optional_json<T: DeserializeOwned>(path: &Path) -> ColorizerResult<Option<T>> {
    match read_json(path) {
        Ok(v) => Ok(Some(v)),
        Err(ColorizerError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub fn json_bytes<T: Serialize>(value: &T) -> ColorizerResult<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(10);
    if bytes.len() > 16 << 20 {
        return Err(ColorizerError::BudgetExhausted(
            "host JSON exceeds 16 MiB; reduce regions or reference patches".into(),
        ));
    }
    Ok(bytes)
}
pub fn write_json<T: Serialize>(path: &Path, value: &T, replace: bool) -> ColorizerResult<()> {
    write_bytes(path, &json_bytes(value)?, replace)
}
pub fn write_bytes(path: &Path, bytes: &[u8], replace: bool) -> ColorizerResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| ColorizerError::InvalidPath("missing parent directory".into()))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path).map_err(|e| e.error)?;
    } else {
        match temp.persist_noclobber(path) {
            Ok(_) => (),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                if read_bounded(path, bytes.len() as u64)? != bytes {
                    return Err(ColorizerError::Conflict(
                        "immutable exchange file differs".into(),
                    ));
                }
            }
            Err(e) => return Err(e.error.into()),
        }
    }
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod size_tests {
    #[test]
    fn oversized_json_cannot_be_published_as_an_unreadable_job() {
        let large = "x".repeat(16 << 20);
        assert!(matches!(
            super::json_bytes(&large),
            Err(colorizer_ir::ColorizerError::BudgetExhausted(_))
        ));
    }
}
