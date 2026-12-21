use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use tempfile::TempPath;

use crate::inventory::{
    checked, current_digest, digest, digest_file, metadata, normalize_root, read_metadata,
    unique_paths, valid_digest,
};
use crate::types::TRANSACTION_DIR;
use crate::{InstallError, InstallResult, OWNERSHIP_MANIFEST, OWNERSHIP_MARKER};

const PENDING: &str = "pending.json";
const COMMITTED: &str = "committed.json";
const ROLLED_BACK: &str = "rolled-back.json";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Swap {
    pub relpath: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    pub ownership: String,
    #[serde(default)]
    pub linked_staging: bool,
    pub swaps: Vec<Swap>,
    pub create_dirs: Vec<String>,
    pub retire_dirs: Vec<String>,
}

impl Journal {
    fn validate(&self) -> InstallResult<()> {
        let Some((manifest, assets)) = self.swaps.split_last() else {
            return Err(InstallError::Invalid(
                "installer journal has no manifest entry",
            ));
        };
        if self.ownership != OWNERSHIP_MARKER || manifest.relpath != OWNERSHIP_MANIFEST {
            return Err(InstallError::Invalid("unrecognized installer journal"));
        }
        unique_paths(assets.iter().map(|swap| swap.relpath.as_str()))?;
        for dirs in [&self.create_dirs, &self.retire_dirs] {
            let mut seen = BTreeSet::new();
            for dir in dirs {
                crate::inventory::asset_path(dir)?;
                if !seen.insert(dir.to_uppercase()) {
                    return Err(InstallError::Invalid(
                        "installer journal has duplicate directories",
                    ));
                }
            }
        }
        for item in &self.swaps {
            if (item.before == item.after && item.relpath != OWNERSHIP_MANIFEST)
                || [&item.before, &item.after]
                    .into_iter()
                    .flatten()
                    .any(|hash| !valid_digest(hash))
            {
                return Err(InstallError::Invalid(
                    "installer journal has an invalid file change",
                ));
            }
        }
        Ok(())
    }
}

fn profile_lock_dir() -> InstallResult<PathBuf> {
    let absolute_env = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(windows) {
        absolute_env("LOCALAPPDATA")
            .map(|base| base.join("numera-comic-colorizer").join("locks"))
    } else {
        absolute_env("XDG_STATE_HOME")
            .or_else(|| {
                absolute_env("HOME").map(|home| home.join(".local").join("state"))
            })
            .map(|base| base.join("numera-comic-colorizer").join("locks"))
    }
    .ok_or(InstallError::Invalid(
        "set an absolute user state directory (LOCALAPPDATA on Windows; XDG_STATE_HOME or HOME on Unix)",
    ))
}

pub(crate) fn lock(root: &Path) -> InstallResult<File> {
    lock_at(
        root,
        &prepare_lock_dir(&profile_lock_dir()?, cfg!(windows))?,
    )
}

#[cfg(feature = "verification")]
pub(crate) fn lock_in(root: &Path, dir: &Path) -> InstallResult<File> {
    lock_at(root, &prepare_lock_dir(dir, false)?)
}

fn prepare_lock_dir(dir: &Path, windows_profile: bool) -> InstallResult<PathBuf> {
    // Refuse redirected state paths before creating files or changing permissions.
    let expected = normalize_root(dir)?;
    fs::create_dir_all(&expected)?;
    let actual = normalize_root(&expected)?;
    verify_lock_dir(expected, actual, windows_profile)
}

fn verify_lock_dir(
    expected: PathBuf,
    actual: PathBuf,
    windows_profile: bool,
) -> InstallResult<PathBuf> {
    // MSIX can redirect newly created LocalAppData directories to private package state.
    if actual != expected
        && !(windows_profile
            && cfg!(windows)
            && normalize_root(&actual)? == actual
            && same_file::is_same_file(&expected, &actual)?)
    {
        return Err(InstallError::UnsafePath(expected));
    }
    Ok(actual)
}

fn lock_at(root: &Path, dir: &Path) -> InstallResult<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let key = if cfg!(windows) {
        root.to_string_lossy().to_uppercase()
    } else {
        root.to_string_lossy().into_owned()
    };
    let path = dir.join(format!(
        "{OWNERSHIP_MARKER}-{}.lock",
        digest(key.as_bytes())
    ));
    metadata(&path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(InstallError::Invalid(
            "installer lock is not a regular file",
        ));
    }
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(InstallError::Busy),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

pub(crate) struct Transaction<'a> {
    root: &'a Path,
    pub journal: Journal,
    created_dirs: Vec<(String, same_file::Handle)>,
}

#[derive(Default)]
struct RollbackStep {
    remove_published: bool,
    restore_backup: bool,
}

impl<'a> Transaction<'a> {
    pub(crate) fn begin(root: &'a Path, journal: Journal) -> InstallResult<Self> {
        Self::begin_with_link(root, journal, |from, to| fs::hard_link(from, to))
    }

    fn begin_with_link(
        root: &'a Path,
        journal: Journal,
        link: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> InstallResult<Self> {
        journal.validate()?;
        let dir = tempfile::Builder::new()
            .prefix(".numera-install-")
            .tempdir_in(root)?;
        let path = dir.path().join(PENDING);
        let file = File::create_new(&path)?;
        serde_json::to_writer(&file, &journal)?;
        crate::inventory::check_metadata_size(file.metadata()?.len())?;
        file.sync_all()?;
        drop(file);
        // On Unix even uninstall uses hard links for backups and journal transitions.
        if cfg!(not(windows)) || journal.swaps.iter().any(|swap| swap.after.is_some()) {
            let probe = dir.path().join("link-probe");
            link(&path, &probe).map_err(InstallError::HardLink)?;
            fs::remove_file(probe)?;
        }
        sync_dir(dir.path())?;
        let path = root.join(TRANSACTION_DIR);
        if metadata(&path)?.is_some() {
            return Err(InstallError::Changed(path));
        }
        fs::rename(dir.path(), &path)?;
        let transaction = Self {
            root,
            journal,
            created_dirs: Vec::new(),
        };
        if let Err(error) = sync_dir(root) {
            return transaction.abort(error);
        }
        Ok(transaction)
    }

    fn dir(&self) -> PathBuf {
        self.root.join(TRANSACTION_DIR)
    }

    pub(crate) fn stage(&self, i: usize) -> PathBuf {
        self.dir().join(format!("s{i}"))
    }

    fn backup(&self, i: usize) -> PathBuf {
        self.dir().join(format!("b{i}"))
    }

    pub(crate) fn publish_one(&self, i: usize, item: &Swap) -> InstallResult<()> {
        let target = self.root.join(&item.relpath);
        verify(
            current_digest(self.root, &item.relpath)?,
            &item.before,
            &target,
        )?;
        if item.before == item.after {
            return Ok(());
        }
        if item.before.is_some() {
            let backup = self.backup(i);
            move_file(&target, &backup)?;
            verify(local_digest(&backup)?, &item.before, &backup)?;
        }
        if item.after.is_some() {
            let stage = self.stage(i);
            verify(local_digest(&stage)?, &item.after, &stage)?;
            // Keep an identity witness until the terminal decision is durable.
            fs::hard_link(&stage, &target)?;
            sync_parent(&target)?;
        }
        verify(
            current_digest(self.root, &item.relpath)?,
            &item.after,
            &target,
        )
    }

    pub(crate) fn publish(mut self, missing_owned: &BTreeSet<String>) -> InstallResult<()> {
        let result = (|| {
            sync_dir(&self.dir())?;
            for dir in &self.journal.create_dirs {
                let path = self.root.join(dir);
                if checked(self.root, dir, true)?.is_some() {
                    return Err(InstallError::Changed(path));
                }
                fs::create_dir(&path)?;
                let identity_path = checked(self.root, dir, true)?
                    .ok_or_else(|| InstallError::Changed(path.clone()))?;
                self.created_dirs
                    .push((dir.clone(), same_file::Handle::from_path(identity_path)?));
                sync_parent(&path)?;
            }
            for (i, item) in self.journal.swaps.iter().enumerate() {
                self.publish_one(i, item)?;
            }
            for path in missing_owned {
                if checked(self.root, path, false)?.is_some() {
                    return Err(InstallError::Changed(self.root.join(path)));
                }
            }
            persist_noclobber(&self.dir().join(PENDING), &self.dir().join(COMMITTED))
        })();
        if let Err(error) = result {
            return self.abort(error);
        }
        sync_dir(&self.dir())?;
        self.clean(COMMITTED)
    }

    pub(crate) fn abort<T>(self, error: InstallError) -> InstallResult<T> {
        match self.rollback() {
            Ok(()) => Err(error),
            Err(rollback) => Err(InstallError::Rollback {
                cause: Box::new(error),
                rollback: Box::new(rollback),
            }),
        }
    }

    fn rollback_step(&self, i: usize, item: &Swap) -> InstallResult<RollbackStep> {
        let target = self.root.join(&item.relpath);
        let current = current_digest(self.root, &item.relpath)?;
        let backup = self.backup(i);
        let saved = local_digest(&backup)?;
        if current == item.before {
            // Both names can survive a crash during backup or restoration.
            if saved.is_some() {
                verify(saved, &item.before, &backup)?;
                if !same_file::is_same_file(&target, &backup)? {
                    return Err(InstallError::Changed(target));
                }
            }
            return Ok(RollbackStep::default());
        }
        let restore_backup = saved.is_some();
        let remove_published = current.is_some();
        verify(saved, &item.before, &backup)?;
        if remove_published {
            verify(current, &item.after, &target)?;
            let stage = self.stage(i);
            // Older updates moved the stage away, leaving only the owned backup.
            // A legacy fresh install with no surviving link is ambiguous.
            let owned = match metadata(&stage)? {
                Some(meta) => meta.is_file() && same_file::is_same_file(&stage, &target)?,
                None => !self.journal.linked_staging && restore_backup,
            };
            if !owned {
                return Err(InstallError::Changed(target));
            }
        }
        Ok(RollbackStep {
            remove_published,
            restore_backup,
        })
    }

    fn rollback(self) -> InstallResult<()> {
        // Check every file before undoing any of them. Recheck each just before changing it.
        for (i, item) in self.journal.swaps.iter().enumerate() {
            self.rollback_step(i, item)?;
        }
        for (i, item) in self.journal.swaps.iter().enumerate().rev() {
            let step = self.rollback_step(i, item)?;
            let target = self.root.join(&item.relpath);
            if step.remove_published {
                fs::remove_file(&target)?;
                sync_parent(&target)?;
            }
            if step.restore_backup {
                move_file(&self.backup(i), &target)?;
            }
        }
        move_file(&self.dir().join(PENDING), &self.dir().join(ROLLED_BACK))?;
        self.clean(ROLLED_BACK)
    }

    fn verify_alias(&self, item: &Swap, local: &Path) -> InstallResult<()> {
        if let Some(target) = checked(self.root, &item.relpath, false)?
            && same_file::is_same_file(target, local)?
        {
            return Ok(());
        }
        Err(InstallError::Changed(local.into()))
    }

    fn cleanup_files(&self, marker: &str) -> InstallResult<BTreeSet<PathBuf>> {
        let mut files = BTreeSet::new();
        for (i, item) in self.journal.swaps.iter().enumerate() {
            if item.after == item.before {
                continue;
            }
            let backup = self.backup(i);
            let saved = if item.before.is_some() {
                local_digest(&backup)?
            } else {
                None
            };
            let has_backup = saved.is_some();
            if has_backup {
                verify(saved, &item.before, &backup)?;
                if marker == ROLLED_BACK {
                    self.verify_alias(item, &backup)?;
                }
                files.insert(backup);
            }
            let stage = self.stage(i);
            if item.after.is_some()
                && let Some(meta) = metadata(&stage)?
            {
                if !meta.is_file() {
                    return Err(InstallError::UnsafePath(stage));
                }
                // Staging may have stopped mid-copy before rollback. A committed stage
                // must still be a link to the published file with its planned contents.
                if marker == COMMITTED {
                    verify(Some(digest_file(&stage)?), &item.after, &stage)?;
                    self.verify_alias(item, &stage)?;
                }
                files.insert(stage);
            } else if marker == COMMITTED && has_backup {
                // Older installers may already have removed the staged name.
                verify(
                    current_digest(self.root, &item.relpath)?,
                    &item.after,
                    &self.root.join(&item.relpath),
                )?;
            }
        }
        Ok(files)
    }

    fn clean(mut self, marker: &str) -> InstallResult<()> {
        let directory = self.dir();
        let pending = directory.join(PENDING);
        let alias = metadata(&pending)?.is_some();
        if alias && !same_file::is_same_file(&pending, directory.join(marker))? {
            return Err(InstallError::Invalid(
                "installer journals are independent files. All copies were kept",
            ));
        }
        let mut files = self.cleanup_files(marker)?;
        if alias {
            files.insert(pending.clone());
        }
        check_entries(&directory, marker, &files)?;
        if files.remove(&pending) {
            // Persist the terminal decision before discarding any rollback copies.
            remove_local_file(&pending)?;
            sync_dir(&directory)?;
        }
        for file in files {
            remove_local_file(&file)?;
        }
        if marker == COMMITTED {
            for dir in self.journal.retire_dirs.iter().rev() {
                if let Some(path) = checked(self.root, dir, true)? {
                    remove_empty_dir(&path)?;
                }
            }
        } else {
            // A recovered journal proves intent only. Live rollback has identity witnesses.
            while let Some((dir, identity)) = self.created_dirs.pop() {
                if let Ok(Some(path)) = checked(self.root, &dir, true)
                    && same_file::Handle::from_path(&path).is_ok_and(|current| current == identity)
                {
                    remove_empty_dir(&path)?;
                }
            }
        }
        check_entries(&directory, marker, &BTreeSet::new())?;
        // Keep a durable terminal decision until all preceding removals are durable.
        sync_dir(&directory)?;
        remove_local_file(&directory.join(marker))?;
        fs::remove_dir(&directory).map_err(InstallError::Cleanup)?;
        sync_dir(self.root)
    }
}

fn check_entries(dir: &Path, marker: &str, known: &BTreeSet<PathBuf>) -> InstallResult<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() != marker && !known.contains(&entry.path()) {
            return Err(InstallError::Cleanup(io::Error::new(
                io::ErrorKind::DirectoryNotEmpty,
                "unrecognized transaction files remain; final marker was retained",
            )));
        }
    }
    Ok(())
}

fn verify(current: Option<String>, expected: &Option<String>, path: &Path) -> InstallResult<()> {
    if &current != expected {
        return Err(InstallError::Changed(path.into()));
    }
    Ok(())
}

fn local_digest(path: &Path) -> InstallResult<Option<String>> {
    match metadata(path)? {
        Some(meta) if meta.is_file() => digest_file(path).map(Some),
        Some(_) => Err(InstallError::UnsafePath(path.into())),
        None => Ok(None),
    }
}

fn remove_local_file(path: &Path) -> InstallResult<()> {
    match metadata(path)? {
        Some(meta) if meta.is_file() => fs::remove_file(path).map_err(InstallError::Cleanup),
        Some(_) => Err(InstallError::UnsafePath(path.into())),
        None => Ok(()),
    }
}

pub(crate) fn remove_empty_dir(path: &Path) -> InstallResult<()> {
    match fs::remove_dir(path) {
        Ok(()) => sync_parent(path),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotFound
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(InstallError::Cleanup(error)),
    }
}

fn persist_noclobber(from: &Path, to: &Path) -> InstallResult<()> {
    #[cfg(windows)]
    {
        let mut path = TempPath::try_from_path(from)?;
        path.disable_cleanup(true);
        path.persist_noclobber(to).map_err(|err| err.error)?;
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(from, to)?;
        if let Err(error) = fs::remove_file(from) {
            fs::remove_file(to)?;
            return Err(error.into());
        }
    }
    Ok(())
}

fn move_file(from: &Path, to: &Path) -> InstallResult<()> {
    persist_noclobber(from, to)?;
    sync_parent(to)?;
    if from.parent() != to.parent() {
        sync_parent(from)?;
    }
    Ok(())
}

fn sync_parent(path: &Path) -> InstallResult<()> {
    let parent = path
        .parent()
        .ok_or(InstallError::Invalid("transaction path has no parent"))?;
    sync_dir(parent)
}

fn sync_dir(path: &Path) -> InstallResult<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    // Windows does not expose a portable directory sync through std.
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(crate) fn recover(root: &Path) -> InstallResult<()> {
    let Some(dir) = checked(root, TRANSACTION_DIR, true)? else {
        return Ok(());
    };
    let mut journals = Vec::new();
    for marker in [COMMITTED, ROLLED_BACK, PENDING] {
        if let Some(path) = checked(&dir, marker, false)? {
            let journal: Journal = serde_json::from_slice(&read_metadata(&path)?)?;
            journal.validate()?;
            journals.push((marker, journal));
        }
    }
    if journals.is_empty() {
        // Cleanup can stop after unlinking its final marker but before removing the directory.
        if fs::read_dir(&dir)?.next().transpose()?.is_none() {
            fs::remove_dir(&dir).map_err(InstallError::Cleanup)?;
            return sync_dir(root);
        }
        return Err(InstallError::Invalid(
            "unrecognized transaction directory; files were left untouched",
        ));
    }
    if journals.len() > 1
        && (journals.len() != 2 || journals[1].0 != PENDING || journals[0].1 != journals[1].1)
    {
        return Err(InstallError::Invalid(
            "conflicting installer journals; files were left untouched",
        ));
    }
    let (marker, journal) = journals.remove(0);
    let transaction = Transaction {
        root,
        journal,
        created_dirs: Vec::new(),
    };
    if marker == PENDING {
        transaction.rollback()
    } else {
        transaction.clean(marker)
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "verification")]
mod verification;
#[cfg(feature = "verification")]
pub use verification::verify_update_recovery;
