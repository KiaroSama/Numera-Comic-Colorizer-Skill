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
    lock_in(root, &profile_lock_dir()?)
}

pub(crate) fn lock_in(root: &Path, dir: &Path) -> InstallResult<File> {
    // Refuse redirected state paths before creating files or changing permissions.
    let dir = normalize_root(dir)?;
    fs::create_dir_all(&dir)?;
    if normalize_root(&dir)? != dir {
        return Err(InstallError::UnsafePath(dir));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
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
        // Probe the target volume before moving any installed file into a backup.
        if journal.swaps.iter().any(|swap| swap.after.is_some()) {
            let probe = dir.path().join("link-probe");
            fs::hard_link(&path, &probe).map_err(InstallError::HardLink)?;
            fs::remove_file(probe)?;
        }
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

    pub(crate) fn publish(self) -> InstallResult<()> {
        let result = (|| {
            sync_dir(&self.dir())?;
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
            if current == item.before {
                // Both names can survive a crash during backup or restoration.
                if saved.is_some()
                    && (saved != item.before || !same_file::is_same_file(&target, &backup)?)
                {
                    return Err(InstallError::Changed(target));
                }
                continue;
            }
            if saved != item.before || (current.is_some() && current != item.after) {
                return Err(InstallError::Changed(target));
            }
            if current.is_some() {
                let stage = self.stage(i);
                // Older updates moved the stage away, leaving only the owned backup.
                // A legacy fresh install with no surviving link is ambiguous.
                let owned = match metadata(&stage)? {
                    Some(meta) => meta.is_file() && same_file::is_same_file(&stage, &target)?,
                    None => !self.journal.linked_staging && saved.is_some(),
                };
                if !owned {
                    return Err(InstallError::Changed(target));
                }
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
        for (i, item) in self.journal.swaps.iter().enumerate() {
            if item.after == item.before {
                continue;
            }
            if item.after.is_some() {
                remove_local_file(&self.stage(i))?;
            }
            if item.before.is_some() {
                remove_local_file(&self.backup(i))?;
            }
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
        for entry in fs::read_dir(&directory)? {
            if entry?.file_name() != marker {
                return Err(InstallError::Cleanup(io::Error::new(
                    io::ErrorKind::DirectoryNotEmpty,
                    "unrecognized transaction files remain; final marker was retained",
                )));
            }
        }
        // Keep a durable terminal decision until all preceding removals are durable.
        sync_dir(&directory)?;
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
    if journals.len() > 1 {
        if journals.len() != 2 || journals[1].0 != PENDING || journals[0].1 != journals[1].1 {
            return Err(InstallError::Invalid(
                "conflicting installer journals; files were left untouched",
            ));
        }
        // A completed link/unlink transition may leave both names for the same journal.
        // Persist the terminal decision before discarding any rollback copies.
        remove_local_file(&dir.join(PENDING))?;
        sync_dir(&dir)?;
    }
    let (marker, journal) = journals.remove(0);
    let transaction = Transaction { root, journal };
    if marker == PENDING {
        transaction.rollback()
    } else {
        transaction.clean(marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interrupted_fixture(root: &Path) -> Transaction<'_> {
        fs::write(root.join("a.txt"), b"v1").unwrap();
        fs::write(root.join("b.txt"), b"original").unwrap();
        fs::write(root.join(OWNERSHIP_MANIFEST), b"manifest v1").unwrap();
        let journal = Journal {
            ownership: OWNERSHIP_MARKER.into(),
            linked_staging: true,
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

    #[test]
    fn recovery_only_removes_a_new_target_linked_to_its_staged_file() {
        for legacy in [false, true] {
            for phase in ["before-stage", "separate", "linked"] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().canonicalize().unwrap();
                let dir = root.join(TRANSACTION_DIR);
                fs::create_dir(&dir).unwrap();
                let mut journal = serde_json::json!({
                    "ownership": OWNERSHIP_MARKER,
                    "swaps": [
                        {"relpath": "new.txt", "before": null, "after": digest(b"same")},
                        {"relpath": OWNERSHIP_MANIFEST, "before": null, "after": digest(b"manifest")}
                    ],
                    "create_dirs": [], "retire_dirs": []
                });
                if !legacy {
                    journal["linked_staging"] = true.into();
                }
                fs::write(dir.join(PENDING), serde_json::to_vec(&journal).unwrap()).unwrap();
                let target = root.join("new.txt");
                if phase != "before-stage" {
                    fs::write(dir.join("s0"), b"same").unwrap();
                }
                if phase == "linked" {
                    fs::hard_link(dir.join("s0"), &target).unwrap();
                } else {
                    fs::write(&target, b"same").unwrap();
                    for _ in 0..2 {
                        assert!(matches!(recover(&root), Err(InstallError::Changed(_))));
                        assert_eq!(fs::read(&target).unwrap(), b"same");
                        assert!(dir.join(PENDING).exists());
                    }
                    fs::rename(&target, root.join("saved.txt")).unwrap();
                }
                recover(&root).unwrap();
                recover(&root).unwrap();
                assert!(!dir.exists());
                assert!(!target.exists());
                if phase != "linked" {
                    assert_eq!(fs::read(root.join("saved.txt")).unwrap(), b"same");
                }
            }
        }
    }

    #[test]
    fn recovery_preserves_independent_replacements_and_the_original_backup() {
        for (replacement, remove_stage) in [
            (b"v1", false),
            (b"v2", false),
            (b"v2", true),
            (b"??", false),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let tx = interrupted_fixture(&root);
            tx.publish_one(0, &tx.journal.swaps[0]).unwrap();
            let target = root.join("a.txt");
            fs::remove_file(&target).unwrap();
            fs::write(&target, replacement).unwrap();
            if remove_stage {
                fs::remove_file(tx.stage(0)).unwrap();
            }
            assert!(matches!(recover(&root), Err(InstallError::Changed(_))));
            assert_eq!(fs::read(&target).unwrap(), replacement);
            assert_eq!(fs::read(tx.backup(0)).unwrap(), b"v1");
            fs::rename(&target, root.join("kept.txt")).unwrap();
            // Simulate a crash after restoring the backup link but before unlinking its old name.
            fs::hard_link(tx.backup(0), &target).unwrap();
            recover(&root).unwrap();
            assert_restored(&root);
            assert_eq!(fs::read(root.join("kept.txt")).unwrap(), replacement);
        }
    }

    #[test]
    fn cleanup_preserves_an_unexpected_backup_for_a_fresh_install() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let dir = root.join(TRANSACTION_DIR);
        fs::create_dir(&dir).unwrap();
        let journal = serde_json::json!({
            "ownership": OWNERSHIP_MARKER,
            "swaps": [
                {"relpath": OWNERSHIP_MANIFEST, "before": null, "after": digest(b"manifest")}
            ],
            "create_dirs": [], "retire_dirs": []
        });
        fs::write(dir.join(COMMITTED), serde_json::to_vec(&journal).unwrap()).unwrap();
        fs::write(dir.join("b0"), b"independent").unwrap();
        assert!(matches!(recover(&root), Err(InstallError::Cleanup(_))));
        assert_eq!(fs::read(dir.join("b0")).unwrap(), b"independent");
        assert!(dir.join(COMMITTED).exists());
        fs::rename(dir.join("b0"), root.join("kept")).unwrap();
        recover(&root).unwrap();
        assert!(!dir.exists());
    }

    fn terminal_marker_with_pending_alias(marker: &str) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        fs::write(root.join("user-notes.md"), b"preserve these notes").unwrap();
        let expected: [&[u8]; 3] = if marker == COMMITTED {
            fs::write(tx.stage(1), b"new").unwrap();
            for (index, swap) in tx.journal.swaps.iter().enumerate() {
                tx.publish_one(index, swap).unwrap();
            }
            [b"v2", b"new", b"manifest v2"]
        } else {
            [b"v1", b"original", b"manifest v1"]
        };
        // Reproduce interruption between the link and unlink in persist_noclobber.
        fs::hard_link(tx.dir().join(PENDING), tx.dir().join(marker)).unwrap();
        for _ in 0..2 {
            recover(&root).unwrap();
            for (name, bytes) in ["a.txt", "b.txt", OWNERSHIP_MANIFEST]
                .into_iter()
                .zip(expected)
            {
                assert_eq!(fs::read(root.join(name)).unwrap(), bytes);
            }
            assert!(!root.join(TRANSACTION_DIR).exists());
            assert_eq!(
                fs::read(root.join("user-notes.md")).unwrap(),
                b"preserve these notes"
            );
        }

        let retry = Transaction::begin(
            &root,
            Journal {
                ownership: OWNERSHIP_MARKER.into(),
                linked_staging: true,
                swaps: vec![
                    Swap {
                        relpath: "a.txt".into(),
                        before: Some(digest(expected[0])),
                        after: Some(digest(b"retry succeeded")),
                    },
                    Swap {
                        relpath: OWNERSHIP_MANIFEST.into(),
                        before: Some(digest(expected[2])),
                        after: Some(digest(b"retry manifest")),
                    },
                ],
                create_dirs: vec![],
                retire_dirs: vec![],
            },
        )
        .unwrap();
        fs::write(retry.stage(0), b"retry succeeded").unwrap();
        fs::write(retry.stage(1), b"retry manifest").unwrap();
        retry.publish().unwrap();
        recover(&root).unwrap();
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"retry succeeded");
        assert_eq!(
            fs::read(root.join(OWNERSHIP_MANIFEST)).unwrap(),
            b"retry manifest"
        );
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), expected[1]);
        assert!(!root.join(TRANSACTION_DIR).exists());
    }

    #[test]
    fn recovery_finishes_a_commit_with_both_terminal_and_pending_markers() {
        terminal_marker_with_pending_alias(COMMITTED);
    }

    #[test]
    fn recovery_finishes_a_rollback_with_both_terminal_and_pending_markers() {
        terminal_marker_with_pending_alias(ROLLED_BACK);
    }

    #[test]
    fn recovery_finishes_cleanup_after_the_last_marker_was_removed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        fs::write(tx.stage(1), b"new").unwrap();
        tx.publish().unwrap();
        // clean removes its last marker immediately before removing this directory.
        fs::create_dir(root.join(TRANSACTION_DIR)).unwrap();
        for _ in 0..2 {
            recover(&root).unwrap();
            assert!(!root.join(TRANSACTION_DIR).exists());
            assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v2");
            assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"new");
            assert_eq!(
                fs::read(root.join(OWNERSHIP_MANIFEST)).unwrap(),
                b"manifest v2"
            );
        }
    }

    #[test]
    fn recovery_preserves_conflicting_terminal_and_pending_journals() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        let mut conflicting = serde_json::to_value(&tx.journal).unwrap();
        conflicting["swaps"][0]["after"] = serde_json::json!(digest(b"another update"));
        let conflicting = serde_json::to_vec(&conflicting).unwrap();
        fs::write(tx.dir().join(COMMITTED), &conflicting).unwrap();
        let pending = fs::read(tx.dir().join(PENDING)).unwrap();
        assert!(recover(&root).is_err());
        assert_eq!(fs::read(tx.dir().join(COMMITTED)).unwrap(), conflicting);
        assert_eq!(fs::read(tx.dir().join(PENDING)).unwrap(), pending);
        assert_eq!(fs::read(tx.stage(0)).unwrap(), b"v2");
        assert_eq!(fs::read(tx.stage(1)).unwrap(), b"corrupted");
        assert_eq!(fs::read(tx.stage(2)).unwrap(), b"manifest v2");
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v1");
    }

    #[test]
    fn recovery_preserves_unrecognized_files_without_a_journal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let directory = root.join(TRANSACTION_DIR);
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("user-notes.md"), b"preserve these notes").unwrap();
        assert!(recover(&root).is_err());
        assert_eq!(
            fs::read(directory.join("user-notes.md")).unwrap(),
            b"preserve these notes"
        );
    }

    #[test]
    fn cleanup_keeps_its_terminal_marker_until_unrecognized_files_are_resolved() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        fs::write(tx.stage(1), b"new").unwrap();
        let directory = tx.dir();
        fs::write(directory.join("user-notes.md"), b"preserve these notes").unwrap();
        assert!(tx.publish().is_err());
        assert!(directory.join(COMMITTED).is_file());
        assert_eq!(
            fs::read(directory.join("user-notes.md")).unwrap(),
            b"preserve these notes"
        );
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v2");
        assert!(recover(&root).is_err());
        assert!(directory.join(COMMITTED).is_file());
        fs::remove_file(directory.join("user-notes.md")).unwrap();
        recover(&root).unwrap();
        assert!(!directory.exists());
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"v2");
    }

    #[test]
    fn recovery_rejects_conflicting_terminal_decisions_with_identical_journals() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = interrupted_fixture(&root);
        fs::rename(tx.dir().join(PENDING), tx.dir().join(COMMITTED)).unwrap();
        fs::hard_link(tx.dir().join(COMMITTED), tx.dir().join(ROLLED_BACK)).unwrap();
        for _ in 0..2 {
            assert!(recover(&root).is_err());
            assert!(tx.dir().join(COMMITTED).is_file());
            assert!(tx.dir().join(ROLLED_BACK).is_file());
            assert_eq!(fs::read(tx.stage(0)).unwrap(), b"v2");
            assert_eq!(fs::read(tx.stage(1)).unwrap(), b"corrupted");
            assert_eq!(fs::read(tx.stage(2)).unwrap(), b"manifest v2");
        }
    }
}
