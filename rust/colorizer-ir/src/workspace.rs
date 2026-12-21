use crate::{
    ColorizerError, ColorizerResult, PDF_GEOMETRY_VERSION, Page, Project, RelativeWorkPath,
    Sha256Digest,
};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Seek, Write},
    path::{Path, PathBuf},
};

const DIRS: &[&str] = &[
    "originals",
    "source",
    "references",
    "masks",
    "jobs",
    "candidates",
    "layers",
    "rendered",
    "review",
    "logs",
    "parallel",
];

#[derive(Clone, Debug)]
pub struct WorkRoot(PathBuf);

impl WorkRoot {
    pub fn create(base: impl AsRef<Path>) -> ColorizerResult<Self> {
        fs::create_dir_all(base.as_ref())?;
        let base = base.as_ref().canonicalize()?;
        match fs::create_dir(base.join("work")) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        let root = Self::open(base)?;
        for dir in DIRS {
            fs::create_dir_all(root.named(dir)?)?;
        }
        Ok(root)
    }

    pub fn open(base: impl AsRef<Path>) -> ColorizerResult<Self> {
        let expected = base.as_ref().canonicalize()?.join("work");
        let actual = expected.canonicalize()?;
        if actual != expected || !actual.is_dir() {
            return Err(ColorizerError::InvalidPath(
                "work must be a real directory inside the selected base".into(),
            ));
        }
        Ok(Self(actual))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn resolve(&self, relative: &RelativeWorkPath) -> ColorizerResult<PathBuf> {
        if self.0.canonicalize()? != self.0 {
            return Err(ColorizerError::InvalidPath("work root changed".into()));
        }
        let mut resolved = self.0.clone();
        for segment in relative.as_str().split('/') {
            resolved.push(segment);
            match resolved.symlink_metadata() {
                Ok(meta) => {
                    let canonical = resolved.canonicalize()?;
                    if meta.file_type().is_symlink()
                        || canonical != resolved
                        || !canonical.starts_with(&self.0)
                    {
                        return Err(ColorizerError::InvalidPath(relative.to_string()));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(resolved)
    }

    pub(crate) fn named(&self, name: &str) -> ColorizerResult<PathBuf> {
        self.resolve(&RelativeWorkPath::new(name)?)
    }

    pub fn lock(&self) -> ColorizerResult<WorkspaceLock> {
        self.lock_named("project.lock")
    }

    /// Validate that a held guard owns this workspace's project lock.
    pub fn validate_lock(&self, lock: &WorkspaceLock) -> ColorizerResult<()> {
        if lock.path != self.named("project.lock")? {
            return Err(ColorizerError::Conflict(
                "workspace lock belongs to another resource".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn lock_named(&self, name: &str) -> ColorizerResult<WorkspaceLock> {
        let path = self.named(name)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        // Keep the inode after release so every holder coordinates on the same file.
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(ColorizerError::LockHeld(name.into())),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        let mut guard = WorkspaceLock { _file: file, path };
        let utc = crate::document::now()?;
        let note = serde_json::to_vec(
            &serde_json::json!({"pid": std::process::id(), "acquired_utc": utc}),
        )?;
        guard._file.set_len(0)?;
        guard._file.rewind()?;
        guard._file.write_all(&note)?;
        guard._file.sync_data()?;
        Ok(guard)
    }
}

pub struct WorkspaceLock {
    _file: File,
    path: PathBuf,
}

impl Drop for WorkspaceLock {
    fn drop(&mut self) {
        // Release ownership even if duplicated or temporarily inherited handles remain open.
        let _ = self._file.unlock();
    }
}

pub fn verify_originals_immutable(root: &WorkRoot, project: &Project) -> ColorizerResult<()> {
    let mut checked = std::collections::BTreeMap::new();
    for page in &project.pages {
        let path = root
            .resolve(&page.original_relpath)
            .map_err(|e| original_error(page, e))?;
        let digest = match checked.entry((path, page.original_byte_limit())) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let hash = match Sha256Digest::from_bounded_file(&e.key().0, e.key().1) {
                    Err(ColorizerError::Io(err)) if err.kind() == io::ErrorKind::NotFound => {
                        return Err(original_error(
                            page,
                            ColorizerError::MissingArtifact(page.original_relpath.to_string()),
                        ));
                    }
                    result => result.map_err(|e| original_error(page, e))?,
                };
                e.insert(hash)
            }
        };
        if *digest != page.original_sha256 {
            return Err(ColorizerError::DigestMismatch(
                page.original_relpath.to_string(),
            ));
        }
    }
    Ok(())
}

fn original_error(page: &Page, error: ColorizerError) -> ColorizerError {
    if !page
        .pdf_transform
        .as_ref()
        .is_some_and(|pdf| pdf.geometry_version < PDF_GEOMETRY_VERSION)
    {
        return error;
    }
    let message = || {
        format!(
            "legacy PDF geometry cannot be verified for {}: the retained original PDF is missing or unreadable ({error}); restore the original bytes or reimport the source PDF",
            page.page_id
        )
    };
    match &error {
        ColorizerError::MissingArtifact(_) => ColorizerError::MissingArtifact(message()),
        ColorizerError::InvalidPath(_) => ColorizerError::InvalidPath(message()),
        ColorizerError::Io(e) => ColorizerError::Io(io::Error::new(e.kind(), message())),
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_drop_releases_lock_while_a_duplicated_handle_survives() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let guard = root.lock().unwrap();
        // A duplicate shares the open-file description just as an inherited handle does.
        let inherited = guard._file.try_clone().unwrap();
        assert!(matches!(root.lock(), Err(ColorizerError::LockHeld(_))));
        drop(guard);
        assert!(root.path().join("project.lock").is_file());
        let reacquired = root
            .lock()
            .expect("dropping the owning guard must release its lock before duplicates close");
        assert!(matches!(root.lock(), Err(ColorizerError::LockHeld(_))));
        drop(inherited);
        drop(reacquired);
        assert!(root.lock().is_ok());
    }
}
