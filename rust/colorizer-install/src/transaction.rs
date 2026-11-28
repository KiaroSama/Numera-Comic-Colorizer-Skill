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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Swap {
    pub relpath: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    pub ownership: String,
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

fn private_lock_dir() -> InstallResult<PathBuf> {
    let absolute_env = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let dir = if cfg!(windows) {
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
    ))?;
    // Refuse redirected state paths before creating files or changing permissions.
    let dir = normalize_root(&dir)?;
    fs::create_dir_all(&dir)?;
    if normalize_root(&dir)? != dir {
        return Err(InstallError::UnsafePath(dir));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

pub(crate) fn lock(root: &Path) -> InstallResult<File> {
    let key = if cfg!(windows) {
        root.to_string_lossy().to_uppercase()
    } else {
        root.to_string_lossy().into_owned()
    };
    // Keep the lockfile in a user-private directory rather than shared temp space.
    let dir = private_lock_dir()?;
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
}

impl<'a> Transaction<'a> {
    pub(crate) fn begin(root: &'a Path, journal: Journal) -> InstallResult<Self> {
        journal.validate()?;
        let dir = tempfile::Builder::new()
            .prefix(".numera-install-")
            .tempdir_in(root)?;
        let path = dir.path().join(PENDING);
        let file = File::create_new(&path)?;
        serde_json::to_writer(&file, &journal)?;
        file.sync_all()?;
        drop(file);
        sync_dir(dir.path())?;
        let path = root.join(TRANSACTION_DIR);
        if metadata(&path)?.is_some() {
            return Err(InstallError::Changed(path));
        }
        fs::rename(dir.path(), &path)?;
        let transaction = Self { root, journal };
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
            move_file(&stage, &target)?;
        }
        verify(
            current_digest(self.root, &item.relpath)?,
            &item.after,
            &target,
        )
    }

    pub(crate) fn publish(self) -> InstallResult<()> {
        let result = (|| {
            for dir in &self.journal.create_dirs {
                let path = self.root.join(dir);
                fs::create_dir(&path)?;
                sync_parent(&path)?;
            }
            for (i, item) in self.journal.swaps.iter().enumerate() {
                self.publish_one(i, item)?;
            }
            persist_noclobber(&self.dir().join(PENDING), &self.dir().join(COMMITTED))
        })();
        if let Err(error) = result {
            return self.abort(error);
        }
        sync_dir(&self.dir())?;
        self.clean(COMMITTED)
    }

    pub(crate) fn abort<T>(&self, error: InstallError) -> InstallResult<T> {
        match self.rollback() {
            Ok(()) => Err(error),
            Err(rollback) => Err(InstallError::Rollback {
                cause: Box::new(error),
                rollback: Box::new(rollback),
            }),
        }
    }

    fn rollback(&self) -> InstallResult<()> {
        for (i, item) in self.journal.swaps.iter().enumerate().rev() {
            let target = self.root.join(&item.relpath);
            let current = current_digest(self.root, &item.relpath)?;
            let backup = self.backup(i);
            let saved = local_digest(&backup)?;
            if current == item.before && (saved.is_none() || saved == item.before) {
                continue;
            }
            if saved != item.before || (current.is_some() && current != item.after) {
                return Err(InstallError::Changed(target));
            }
            if current.is_some() {
                fs::remove_file(&target)?;
                sync_parent(&target)?;
            }
            if saved.is_some() {
                move_file(&backup, &target)?;
            }
        }
        move_file(&self.dir().join(PENDING), &self.dir().join(ROLLED_BACK))?;
        self.clean(ROLLED_BACK)
    }

    fn clean(&self, marker: &str) -> InstallResult<()> {
        for (i, _) in self.journal.swaps.iter().enumerate() {
            remove_local_file(&self.stage(i))?;
            remove_local_file(&self.backup(i))?;
        }
        let dirs = if marker == COMMITTED {
            &self.journal.retire_dirs
        } else {
            &self.journal.create_dirs
        };
        for dir in dirs.iter().rev() {
            if let Some(path) = checked(self.root, dir, true)? {
                remove_empty_dir(&path)?;
            }
        }
        let directory = self.dir();
        remove_local_file(&directory.join(marker))?;
        fs::remove_dir(&directory).map_err(InstallError::Cleanup)?;
        sync_dir(self.root)
    }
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
    for (marker, committed) in [(COMMITTED, true), (ROLLED_BACK, true), (PENDING, false)] {
        if let Some(path) = checked(&dir, marker, false)? {
            let journal: Journal = serde_json::from_slice(&read_metadata(&path)?)?;
            journal.validate()?;
            let transaction = Transaction { root, journal };
            return if committed {
                transaction.clean(marker)
            } else {
                transaction.rollback()
            };
        }
    }
    Err(InstallError::Invalid(
        "unrecognized transaction directory; files were left untouched",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn missing_user_state_directory_does_not_change_parent_permissions() {
        use std::os::unix::fs::PermissionsExt;
        const CHILD_ROOT: &str = "NUMERA_INSTALL_LOCK_TEST_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = PathBuf::from(root);
            let parent = root.parent().unwrap();
            let before = fs::metadata(parent).unwrap().permissions().mode() & 0o777;
            let result = private_lock_dir();
            assert_eq!(
                fs::metadata(parent).unwrap().permissions().mode() & 0o777,
                before,
                "selecting a lock directory changed unrelated parent permissions"
            );
            assert!(
                result.is_err(),
                "missing private state directory must fail safely"
            );
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("transaction::tests::missing_user_state_directory_does_not_change_parent_permissions")
            .env_remove("XDG_STATE_HOME")
            .env_remove("HOME")
            .env(CHILD_ROOT, temp.path().join("new-install"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child test failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn empty_and_relative_state_paths_are_not_used() {
        const CHILD: &str = "NUMERA_INSTALL_INVALID_STATE_TEST";
        if std::env::var_os(CHILD).is_some() {
            assert!(private_lock_dir().is_err());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        for value in ["", "relative-state-directory"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("transaction::tests::empty_and_relative_state_paths_are_not_used")
                .current_dir(temp.path())
                .env("XDG_STATE_HOME", value)
                .env("HOME", value)
                .env("LOCALAPPDATA", value)
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_state_directory_does_not_change_destination_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        const CHILD_ROOT: &str = "NUMERA_INSTALL_SYMLINK_STATE_TEST_ROOT";
        if std::env::var_os(CHILD_ROOT).is_some() {
            assert!(matches!(
                private_lock_dir(),
                Err(InstallError::UnsafePath(_))
            ));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let unrelated = temp.path().join("unrelated");
        fs::create_dir(&unrelated).unwrap();
        fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
        let state = temp.path().join("state");
        fs::create_dir_all(state.join("numera-comic-colorizer")).unwrap();
        symlink(&unrelated, state.join("numera-comic-colorizer/locks")).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("transaction::tests::symlinked_state_directory_does_not_change_destination_permissions")
            .env("XDG_STATE_HOME", state)
            .env(CHILD_ROOT, temp.path().join("install-target"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(
            fs::metadata(unrelated).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    fn interrupted_fixture(root: &Path) -> Transaction<'_> {
        fs::write(root.join("a.txt"), b"v1").unwrap();
        fs::write(root.join("b.txt"), b"original").unwrap();
        fs::write(root.join(OWNERSHIP_MANIFEST), b"manifest v1").unwrap();
        let journal = Journal {
            ownership: OWNERSHIP_MARKER.into(),
            swaps: [
                ("a.txt", b"v1".as_slice(), b"v2".as_slice()),
                ("b.txt", b"original".as_slice(), b"new".as_slice()),
                (
                    OWNERSHIP_MANIFEST,
                    b"manifest v1".as_slice(),
                    b"manifest v2".as_slice(),
                ),
            ]
            .into_iter()
            .map(|(relpath, before, after)| Swap {
                relpath: relpath.into(),
                before: Some(digest(before)),
                after: Some(digest(after)),
            })
            .collect(),
            create_dirs: vec![],
            retire_dirs: vec![],
        };
        let tx = Transaction::begin(root, journal).unwrap();
        fs::write(tx.stage(0), b"v2").unwrap();
        fs::write(tx.stage(1), b"corrupted").unwrap();
        fs::write(tx.stage(2), b"manifest v2").unwrap();
        tx
    }

    fn assert_restored(root: &Path) {
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v1");
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"original");
        assert_eq!(
            fs::read(root.join(OWNERSHIP_MANIFEST)).unwrap(),
            b"manifest v1"
        );
        assert!(!root.join(TRANSACTION_DIR).exists());
    }

    #[test]
    fn mid_update_digest_failure_restores_both_swapped_and_backed_up_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        assert!(matches!(tx.publish(), Err(InstallError::Changed(_))));
        assert_restored(&root);
    }

    #[test]
    fn recovery_reverses_an_abandoned_update() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        {
            let tx = interrupted_fixture(&root);
            tx.publish_one(0, &tx.journal.swaps[0]).unwrap();
        }
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v2");
        recover(&root).unwrap();
        assert_restored(&root);
    }
}
