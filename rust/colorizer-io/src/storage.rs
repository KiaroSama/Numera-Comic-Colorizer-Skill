use crate::invalid;
use colorizer_ir::{ColorizerError, ColorizerResult, RelativeWorkPath, WorkRoot};
use same_file::Handle;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, serde::Serialize)]
pub struct StorageReport {
    pub logical_bytes: u64,
    pub unique_bytes: Option<u64>,
    pub proven_reclaimable_bytes: u64,
    pub groups: BTreeMap<&'static str, u64>,
    pub skipped_entries: usize,
}

fn group(relative: &Path) -> &'static str {
    match relative.iter().next().and_then(|part| part.to_str()) {
        Some("originals" | "source") => "sources",
        Some("exports") => "outputs",
        Some("logs") => "diagnostics",
        Some(
            "review" | "references" | "parallel" | "rendered" | "layers" | "masks" | "jobs"
            | "candidates" | "guides" | "regions" | "project.json" | "project.lock"
            | "color-bible.json" | "style-lock.json" | "scene-context.json" | "cast",
        ) => "resume",
        _ => "unknown",
    }
}

fn unique_bytes(files: BTreeMap<u64, Vec<PathBuf>>) -> Option<u64> {
    let mut total = 0_u64;
    for (size, paths) in files {
        if size == 0 {
            continue;
        }
        // Only equal lengths can alias. Drop open identity handles between groups.
        let mut seen = HashSet::new();
        for path in paths {
            if seen.len() >= 512 {
                return None;
            }
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() != size || path.canonicalize().ok()? != path {
                return None;
            }
            if seen.insert(Handle::from_path(&path).ok()?) {
                total = total.checked_add(size)?;
            }
        }
    }
    Some(total)
}

fn shared_lock(root: &WorkRoot, name: &str) -> ColorizerResult<Option<File>> {
    let lock_path = root.resolve(&RelativeWorkPath::new(name)?)?;
    match lock_path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            let file = File::open(lock_path)?;
            file.try_lock_shared().map_err(|err| match err {
                fs::TryLockError::WouldBlock => ColorizerError::LockHeld(name.into()),
                fs::TryLockError::Error(e) => e.into(),
            })?;
            Ok(Some(file))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        _ => Err(invalid(format!("expected a regular lock: {name}"))),
    }
}

/// Hold the existing import and project locks without creating or modifying them.
/// Refuse the read if a previously absent lock appears before it finishes.
pub fn with_read_snapshot<T>(
    root: &WorkRoot,
    read: impl FnOnce() -> ColorizerResult<T>,
) -> ColorizerResult<T> {
    // Import promotion acquires the project lock after the import lock.
    let import_lock = shared_lock(root, ".import.lock")?;
    let project_lock = shared_lock(root, "project.lock")?;
    let result = read()?;
    for (name, lock) in [
        (".import.lock", &import_lock),
        ("project.lock", &project_lock),
    ] {
        if lock.is_none() && root.resolve(&RelativeWorkPath::new(name)?)?.try_exists()? {
            return Err(ColorizerError::Conflict(format!(
                "{name} appeared during the read-only snapshot"
            )));
        }
    }
    Ok(result)
}

/// Inventory the work tree without creating a lock, logging to it or parsing chapter content.
pub fn storage_report(root: &WorkRoot) -> ColorizerResult<StorageReport> {
    with_read_snapshot(root, || inventory(root))
}

fn inventory(root: &WorkRoot) -> ColorizerResult<StorageReport> {
    let mut report = StorageReport::default();
    let mut files = BTreeMap::<u64, Vec<PathBuf>>::new();
    let mut stack = vec![root.path().to_owned()];
    let mut entries = 0;
    while let Some(dir) = stack.pop() {
        if dir.canonicalize().as_deref().ok() != Some(dir.as_path()) {
            report.skipped_entries += 1;
            continue;
        }
        let Ok(children) = fs::read_dir(&dir) else {
            report.skipped_entries += 1;
            continue;
        };
        for child in children {
            entries += 1;
            if entries > 100_000 {
                return Err(ColorizerError::BudgetExhausted(
                    "storage report entries".into(),
                ));
            }
            let Ok((path, meta)) = child.and_then(|c| Ok((c.path(), c.metadata()?))) else {
                report.skipped_entries += 1;
                continue;
            };
            if meta.file_type().is_symlink() || path.canonicalize().as_ref().ok() != Some(&path) {
                report.skipped_entries += 1;
            } else if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let relative = path
                    .strip_prefix(root.path())
                    .map_err(|_| invalid("outside work root"))?;
                report.logical_bytes = report
                    .logical_bytes
                    .checked_add(meta.len())
                    .ok_or_else(|| invalid("storage byte count overflow"))?;
                *report.groups.entry(group(relative)).or_default() += meta.len();
                files.entry(meta.len()).or_default().push(path);
            } else {
                report.skipped_entries += 1;
            }
        }
    }
    if report.skipped_entries == 0 {
        report.unique_bytes = unique_bytes(files);
    }
    Ok(report)
}
