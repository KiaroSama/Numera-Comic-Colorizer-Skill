//! Roll back interrupted multi-file state changes before loading a project.

use crate::{
    ColorizerError, ColorizerResult, PageId, RelativeWorkPath, Sha256Digest, WorkRoot,
    WorkspaceLock,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
};

const INTENT: &str = "artifacts.intent.json";
const MAX_INTENT_BYTES: usize = 16 * 1024 * 1024;
const PREFIX: &str = "artifact-transaction-";

#[derive(Serialize, Deserialize)]
struct Snapshot {
    path: RelativeWorkPath,
    sha256: Option<Sha256Digest>,
}

#[derive(Serialize, Deserialize)]
struct Intent {
    schema_version: u32,
    directory: String,
    files: Vec<Snapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_attempt: Option<PageId>,
    #[serde(default)]
    masks: Vec<MaskRevision>,
}

#[derive(Serialize, Deserialize)]
struct MaskRevision {
    page_id: PageId,
    revision: u64,
    existing: BTreeSet<String>,
}

impl MaskRevision {
    fn owns(&self, name: &str) -> bool {
        mask_prefix(name).is_some_and(|prefix| prefix == self.prefix())
    }

    fn prefix(&self) -> String {
        format!("{}-{}", self.page_id, self.revision)
    }
}

fn mask_prefix(name: &str) -> Option<&str> {
    let stem = [
        "-auto-p.png",
        "-artwork.png",
        "-p.png",
        "-e.png",
        "-u.png",
        "-a.png",
        "-r.png",
        ".meta.json",
    ]
    .into_iter()
    .find_map(|suffix| name.strip_suffix(suffix))?;
    let (prefix, digest) = stem.rsplit_once('-')?;
    (digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(prefix)
}

fn mask_names(
    root: &WorkRoot,
    masks: &[MaskRevision],
) -> ColorizerResult<BTreeMap<String, BTreeSet<String>>> {
    let mut names: BTreeMap<_, BTreeSet<_>> = masks
        .iter()
        .map(|mask| (mask.prefix(), BTreeSet::new()))
        .collect();
    if !names.is_empty() {
        for entry in fs::read_dir(root.named("masks")?)? {
            let name = entry?.file_name();
            if let Some(name) = name.to_str()
                && let Some(rows) = mask_prefix(name).and_then(|prefix| names.get_mut(prefix))
            {
                root.resolve(&RelativeWorkPath::new(format!("masks/{name}"))?)?;
                rows.insert(name.to_owned());
            }
        }
    }
    Ok(names)
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn reg_ir_invalid_mask_transactions_are_rejected_before_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let id = PageId::new("p1").unwrap();
        for revisions in [
            vec![(id.clone(), 0)],
            vec![(id.clone(), 1), (id.clone(), 1)],
        ] {
            let mut invoked = false;
            let result = with_mask_artifact_transaction(&root, &lock, &[], &revisions, || {
                invoked = true;
                Err::<(), _>(ColorizerError::Conflict("simulated failure".into()))
            });
            assert!(result.is_err());
            assert!(!invoked);
            assert!(!root.named(INTENT).unwrap().exists());
        }
    }

    #[test]
    fn reg_ir_recovery_removes_legacy_duplicate_namespace_files_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let id = PageId::new("p1").unwrap();
        let generated = root
            .named(&format!(
                "masks/p1-1-{}-p.png",
                Sha256Digest::from_bytes(b"mask")
            ))
            .unwrap();
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: ColorizerResult<()> =
                with_mask_artifact_transaction(&root, &lock, &[], &[(id, 1)], || {
                    fs::write(&generated, b"unfinished mask")?;
                    panic!("simulated interruption");
                });
        }));
        assert!(interrupted.is_err());
        let path = root.named(INTENT).unwrap();
        let mut intent: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let masks = intent["masks"].as_array_mut().unwrap();
        masks.push(masks[0].clone());
        fs::write(&path, serde_json::to_vec(&intent).unwrap()).unwrap();
        recover(&root).unwrap();
        assert!(!generated.exists());
        assert!(!path.exists());
    }

    #[test]
    fn reg_ir_recovery_rejects_conflicting_legacy_namespace_snapshots() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let id = PageId::new("p1").unwrap();
        let mask = RelativeWorkPath::new(format!(
            "masks/p1-1-{}-p.png",
            Sha256Digest::from_bytes(b"mask")
        ))
        .unwrap();
        let generated = root.resolve(&mask).unwrap();
        fs::write(&generated, b"accepted mask").unwrap();
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: ColorizerResult<()> =
                with_mask_artifact_transaction(&root, &lock, &[], &[(id.clone(), 1)], || {
                    fs::write(&generated, b"unfinished mask")?;
                    panic!("simulated interruption");
                });
        }));
        assert!(interrupted.is_err());
        let path = root.named(INTENT).unwrap();
        let mut intent: Intent = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let index = intent
            .files
            .iter()
            .position(|row| row.path == mask)
            .unwrap();
        let backup = backup_path(&root, &intent, index).unwrap();
        intent.masks.push(MaskRevision {
            page_id: id,
            revision: 1,
            existing: BTreeSet::new(),
        });
        for duplicate in [true, false] {
            if !duplicate {
                intent.masks.remove(0);
            }
            let bytes = serde_json::to_vec(&intent).unwrap();
            fs::write(&path, &bytes).unwrap();
            assert!(matches!(recover(&root), Err(ColorizerError::Validation(_))));
            assert_eq!(fs::read(&generated).unwrap(), b"unfinished mask");
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::read(&backup).unwrap(), b"accepted mask");
        }
    }

    #[test]
    fn reg_mask_scans_exact_namespaces() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let masks = [("p1", 2), ("p1-2", 3)].map(|(page, revision)| MaskRevision {
            page_id: PageId::new(page).unwrap(),
            revision,
            existing: BTreeSet::new(),
        });
        let hash = "0".repeat(64);
        let first = format!("p1-2-{hash}-auto-p.png");
        let second = format!("p1-2-3-{hash}.meta.json");
        for name in [
            &first,
            &second,
            &format!("p1-1-{hash}-p.png"),
            &format!("p1-2-{hash}-notes.png"),
        ] {
            fs::write(root.path().join("masks").join(name), b"test").unwrap();
        }
        let index = mask_names(&root, &masks).unwrap();
        assert_eq!(index["p1-2"], BTreeSet::from([first]));
        assert_eq!(index["p1-2-3"], BTreeSet::from([second]));
        let new = format!("p1-2-{hash}-p.png");
        fs::write(root.path().join("masks").join(&new), b"later").unwrap();
        assert!(mask_names(&root, &masks).unwrap()["p1-2"].contains(&new));
    }
}

fn sync_accepted(root: &WorkRoot, intent: &Intent) -> ColorizerResult<()> {
    let mut paths: BTreeSet<_> = intent
        .files
        .iter()
        .map(|file| file.path.as_str().to_owned())
        .collect();
    for names in mask_names(root, &intent.masks)?.into_values() {
        paths.extend(names.into_iter().map(|name| format!("masks/{name}")));
    }
    let mut parents = BTreeSet::new();
    for path in paths {
        let path = root.resolve(&RelativeWorkPath::new(path)?)?;
        match fs::OpenOptions::new().write(true).open(&path) {
            Ok(file) => file.sync_all()?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
        if let Some(parent) = path.parent() {
            parents.insert(parent.to_path_buf());
        }
    }
    for parent in parents {
        sync_directory(&parent)?;
    }
    Ok(())
}

impl Intent {
    fn allows(&self, path: &RelativeWorkPath, existed: bool) -> bool {
        if let Some(id) = &self.host_attempt {
            return matches!(
                path.as_str(),
                "project.json" | "project.intent.json" | "host-capabilities.json"
            ) || path.as_str() == format!("jobs/{id}.attempts.json");
        }
        transaction_path(path, existed)
    }
}

fn transaction_path(path: &RelativeWorkPath, existed: bool) -> bool {
    if let Some(name) = path.as_str().strip_prefix("jobs/job-") {
        // Only new request/prompt pairs belong to preparation. Retained jobs and
        // their attempt histories remain immutable from the journal's perspective.
        let digest = name
            .strip_suffix(".prompt.json")
            .or_else(|| name.strip_suffix(".json"));
        return !existed && digest.is_some_and(|s| Sha256Digest::new(s).is_ok());
    }
    matches!(
        path.as_str(),
        "project.json"
            | "project.intent.json"
            | "color-bible.json"
            | "color-memory.md"
            | "style-lock.json"
            | "scene-context.json"
            | "palette-dependencies.json"
            | "parallel/plan.json"
            | "parallel/merged.json"
            | "batch-generation.json"
    ) || path.as_str().split_once('/').is_some_and(|(top, _)| {
        matches!(
            top,
            "masks" | "regions" | "layers" | "rendered" | "review" | "references"
        )
    })
}

fn sync_directory(path: &Path) -> ColorizerResult<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn backup_path(
    root: &WorkRoot,
    intent: &Intent,
    index: usize,
) -> ColorizerResult<std::path::PathBuf> {
    root.resolve(&RelativeWorkPath::new(format!(
        "{}/{index}.bak",
        intent.directory
    ))?)
}

fn finish(root: &WorkRoot, intent: &Intent) -> ColorizerResult<()> {
    fs::remove_file(root.named(INTENT)?)?;
    sync_directory(root.path())?;
    // Once the intent is removed, only unreachable rollback copies remain.
    if fs::remove_dir_all(root.resolve(&RelativeWorkPath::new(intent.directory.clone())?)?).is_err()
    {
        eprintln!(
            "[{}] [WARNING] [state] Completed transaction backups could not be removed",
            crate::document::now()?
        );
    }
    Ok(())
}

fn check_intent_size(size: usize) -> ColorizerResult<()> {
    if size > MAX_INTENT_BYTES {
        return Err(ColorizerError::BudgetExhausted(
            "artifact transaction manifest".into(),
        ));
    }
    Ok(())
}

/// Requires the caller to hold the workspace lock, just like project journal recovery.
pub(crate) fn recover(root: &WorkRoot) -> ColorizerResult<()> {
    let mut file = match fs::File::open(root.named(INTENT)?) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_INTENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    check_intent_size(bytes.len())?;
    let intent: Intent = serde_json::from_slice(&bytes)?;
    let mut seen = BTreeSet::new();
    if intent.schema_version != 1
        || !intent.directory.starts_with(PREFIX)
        || intent.directory.contains(['/', '\\'])
        || intent.files.is_empty()
        || (intent.host_attempt.is_some() && (intent.files.len() != 4 || !intent.masks.is_empty()))
    {
        return Err(ColorizerError::Validation(
            "invalid artifact transaction".into(),
        ));
    }
    // Validate every backup before restoring any accepted artifact.
    for (index, snapshot) in intent.files.iter().enumerate() {
        if !intent.allows(&snapshot.path, snapshot.sha256.is_some())
            || !seen.insert(snapshot.path.as_str())
        {
            return Err(ColorizerError::Validation(
                "invalid transaction destination".into(),
            ));
        }
        root.resolve(&snapshot.path)?;
        if let Some(expected) = &snapshot.sha256 {
            let backup = backup_path(root, &intent, index)?;
            if Sha256Digest::from_file(backup)? != *expected {
                return Err(ColorizerError::DigestMismatch(
                    "artifact transaction backup".into(),
                ));
            }
        }
    }
    if !seen.contains("project.json") || !seen.contains("project.intent.json") {
        return Err(ColorizerError::Validation(
            "transaction omits project journal".into(),
        ));
    }
    let mut mask_cleanup = BTreeSet::new();
    let names = mask_names(root, &intent.masks)?;
    let mut existing_masks = BTreeMap::new();
    for mask in &intent.masks {
        if mask.revision == 0 || mask.existing.iter().any(|name| !mask.owns(name)) {
            return Err(ColorizerError::Validation(
                "invalid transaction mask namespace".into(),
            ));
        }
        let prefix = mask.prefix();
        if let Some(existing) = existing_masks.insert(prefix.clone(), &mask.existing) {
            if existing != &mask.existing {
                return Err(ColorizerError::Validation(
                    "conflicting transaction mask namespace snapshots".into(),
                ));
            }
            continue;
        }
        mask_cleanup.extend(
            names[&prefix]
                .difference(&mask.existing)
                .map(|name| RelativeWorkPath::new(format!("masks/{name}")))
                .collect::<ColorizerResult<Vec<_>>>()?,
        );
    }
    if intent
        .files
        .iter()
        .any(|snapshot| snapshot.sha256.is_some() && mask_cleanup.contains(&snapshot.path))
    {
        return Err(ColorizerError::Validation(
            "transaction would discard a restored mask backup".into(),
        ));
    }
    for (index, snapshot) in intent.files.iter().enumerate() {
        let destination = root.resolve(&snapshot.path)?;
        match &snapshot.sha256 {
            Some(_) => {
                let parent = destination
                    .parent()
                    .ok_or_else(|| ColorizerError::InvalidPath("transaction parent".into()))?;
                let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                let mut backup = fs::File::open(backup_path(root, &intent, index)?)?;
                std::io::copy(&mut backup, &mut staged)?;
                staged.flush()?;
                staged.as_file().sync_all()?;
                staged.persist(&destination).map_err(|error| error.error)?;
                sync_directory(parent)?;
            }
            None => match fs::remove_file(&destination) {
                Ok(()) => sync_directory(destination.parent().unwrap_or(root.path()))?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            },
        }
    }
    for relative in mask_cleanup {
        fs::remove_file(root.resolve(&relative)?)?;
    }
    if !intent.masks.is_empty() {
        sync_directory(&root.named("masks")?)?;
    }
    finish(root, &intent)
}

/// Keep mutable pointers and project state together on errors or process interruption.
/// Call after loading the project and hold `lock` until this function returns.
/// Revision-addressed immutable artifacts can be written directly; list every mutable
/// destination in `paths`. New host requests and prompts may be enrolled as a batch.
/// A failed transaction preserves the prior accepted state.
pub fn with_artifact_transaction<T>(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    paths: &[RelativeWorkPath],
    action: impl FnOnce() -> ColorizerResult<T>,
) -> ColorizerResult<T> {
    transaction(root, lock, paths, &[], None, action)
}

/// Also remove unpublished generated mask files when an operation is rolled back.
/// Only the declared page/revision namespaces and known generated suffixes are owned.
pub fn with_mask_artifact_transaction<T>(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    paths: &[RelativeWorkPath],
    revisions: &[(PageId, u64)],
    action: impl FnOnce() -> ColorizerResult<T>,
) -> ColorizerResult<T> {
    transaction(root, lock, paths, revisions, None, action)
}

/// Only a reservation may update the observation and its single validated job history together.
pub fn with_host_attempt_transaction<T>(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    job_id: &str,
    action: impl FnOnce() -> ColorizerResult<T>,
) -> ColorizerResult<T> {
    let id = PageId::new(job_id)?;
    let paths = [
        RelativeWorkPath::new("host-capabilities.json")?,
        RelativeWorkPath::new(format!("jobs/{id}.attempts.json"))?,
    ];
    transaction(root, lock, &paths, &[], Some(id), action)
}

fn transaction<T>(
    root: &WorkRoot,
    lock: &WorkspaceLock,
    paths: &[RelativeWorkPath],
    revisions: &[(PageId, u64)],
    host_attempt: Option<PageId>,
    action: impl FnOnce() -> ColorizerResult<T>,
) -> ColorizerResult<T> {
    root.validate_lock(lock)?;
    if root.named(INTENT)?.exists() {
        return Err(ColorizerError::Conflict(
            "unfinished artifact transaction; reload the project".into(),
        ));
    }
    let mut unique = BTreeSet::new();
    let mut paths = paths.to_vec();
    paths.extend([
        RelativeWorkPath::new("project.json")?,
        RelativeWorkPath::new("project.intent.json")?,
    ]);
    paths.retain(|path| unique.insert(path.as_str().to_owned()));
    let staging = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(root.path())?;
    let directory = staging
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ColorizerError::InvalidPath("transaction directory".into()))?
        .to_owned();
    let mut intent = Intent {
        schema_version: 1,
        directory,
        files: Vec::new(),
        host_attempt,
        masks: Vec::new(),
    };
    for (page_id, revision) in revisions {
        intent.masks.push(MaskRevision {
            page_id: page_id.clone(),
            revision: *revision,
            existing: BTreeSet::new(),
        });
    }
    let names = mask_names(root, &intent.masks)?;
    if names.len() != intent.masks.len() || intent.masks.iter().any(|mask| mask.revision == 0) {
        return Err(ColorizerError::Validation(
            "invalid or duplicate transaction mask namespace".into(),
        ));
    }
    for mask in &mut intent.masks {
        mask.existing = names[&mask.prefix()].clone();
        for name in &mask.existing {
            let path = format!("masks/{name}");
            if unique.insert(path.clone()) {
                paths.push(RelativeWorkPath::new(path)?);
            }
        }
    }
    for (index, relative) in paths.into_iter().enumerate() {
        let path = root.resolve(&relative)?;
        let metadata = fs::metadata(&path);
        if !intent.allows(&relative, metadata.is_ok()) {
            return Err(ColorizerError::InvalidPath(
                "transaction cannot replace immutable source or control files".into(),
            ));
        }
        let hash = match metadata {
            Ok(metadata) if metadata.is_file() => {
                let backup = staging.path().join(format!("{index}.bak"));
                let mut source = fs::File::open(&path)?;
                let mut saved = fs::File::create_new(&backup)?;
                std::io::copy(&mut source, &mut saved)?;
                saved.sync_all()?;
                Some(Sha256Digest::from_file(backup)?)
            }
            Ok(_) => {
                return Err(ColorizerError::InvalidPath(
                    "transaction destination is not a file".into(),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        intent.files.push(Snapshot {
            path: relative,
            sha256: hash,
        });
    }
    sync_directory(staging.path())?;
    let intent_bytes = serde_json::to_vec(&intent)?;
    check_intent_size(intent_bytes.len())?;
    let intent_path = root.named(INTENT)?;
    let retained = staging.keep();
    if let Err(error) = crate::journal::atomic_write(&intent_path, &intent_bytes) {
        // Directory sync can fail after publication; never discard live recovery data.
        if matches!(intent_path.try_exists(), Ok(false)) {
            let _ = fs::remove_dir_all(retained);
        }
        return Err(error);
    }
    let result = (|| {
        // Old failed versions may have left uncommitted next-revision metadata.
        // Preserve it in backups, then regenerate only this owned mask namespace.
        for mask in &intent.masks {
            for name in &mask.existing {
                fs::remove_file(root.resolve(&RelativeWorkPath::new(format!("masks/{name}"))?)?)?;
            }
        }
        let value = action()?;
        sync_accepted(root, &intent)?;
        Ok(value)
    })();
    match result {
        Ok(value) => {
            finish(root, &intent)?;
            Ok(value)
        }
        Err(error) => match recover(root) {
            Ok(()) => Err(error),
            Err(recovery) => Err(ColorizerError::Conflict(format!(
                "command failed ({error}); rollback requires recovery ({recovery})"
            ))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_writer_and_recovery_share_the_same_size_limit() {
        assert!(check_intent_size(16 * 1024 * 1024).is_ok());
        assert!(matches!(
            check_intent_size(16 * 1024 * 1024 + 1),
            Err(ColorizerError::BudgetExhausted(_))
        ));
    }

    #[test]
    fn interrupted_planning_rolls_back_both_files_and_leaves_receipts_alone() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let plan = RelativeWorkPath::new("parallel/plan.json").unwrap();
        let generation = RelativeWorkPath::new("batch-generation.json").unwrap();
        let receipt = RelativeWorkPath::new("parallel/shard-0.receipt.json").unwrap();
        fs::write(root.resolve(&plan).unwrap(), b"issued").unwrap();
        fs::write(root.resolve(&receipt).unwrap(), b"prior work").unwrap();
        let result: ColorizerResult<()> =
            with_artifact_transaction(&root, &lock, &[plan.clone(), generation.clone()], || {
                fs::write(root.resolve(&plan)?, b"next")?;
                fs::write(root.resolve(&generation)?, b"pending")?;
                Err(ColorizerError::Conflict("interruption".into()))
            });
        assert!(matches!(result, Err(ColorizerError::Conflict(_))));
        assert_eq!(fs::read(root.resolve(&plan).unwrap()).unwrap(), b"issued");
        assert!(!root.resolve(&generation).unwrap().exists());
        assert!(
            with_artifact_transaction(&root, &lock, std::slice::from_ref(&receipt), || Ok(()))
                .is_err()
        );
        assert_eq!(
            fs::read(root.resolve(&receipt).unwrap()).unwrap(),
            b"prior work"
        );
    }

    #[test]
    fn interrupted_reservation_restores_exactly_its_observation_and_history() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let observation = root.named("host-capabilities.json").unwrap();
        let history = root.named("jobs/test-job.attempts.json").unwrap();
        let other = root.named("jobs/another-job.attempts.json").unwrap();
        fs::write(&observation, b"prior host").unwrap();
        fs::write(&other, b"other receipt").unwrap();
        for prior in [None, Some(b"prior receipt".as_slice())] {
            if let Some(bytes) = prior {
                fs::write(&history, bytes).unwrap();
            }
            let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _: ColorizerResult<()> =
                    with_host_attempt_transaction(&root, &lock, "test-job", || {
                        fs::write(&observation, b"new host")?;
                        fs::write(&history, b"new receipt")?;
                        panic!("interrupted before commit");
                    });
            }));
            assert!(interrupted.is_err());
            recover(&root).unwrap();
            assert_eq!(fs::read(&observation).unwrap(), b"prior host");
            assert_eq!(fs::read(&history).ok().as_deref(), prior);
            assert_eq!(fs::read(&other).unwrap(), b"other receipt");
        }
    }

    #[test]
    fn interrupted_transaction_restores_existing_files_and_removes_new_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let current = RelativeWorkPath::new("rendered/page.png").unwrap();
        let new = RelativeWorkPath::new("layers/page.json").unwrap();
        let job = RelativeWorkPath::new(format!(
            "jobs/job-{}.json",
            Sha256Digest::from_bytes(b"job")
        ))
        .unwrap();
        fs::write(root.resolve(&current).unwrap(), b"approved").unwrap();
        fs::write(root.named("project.json").unwrap(), b"prior project").unwrap();
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = with_artifact_transaction(
                &root,
                &lock,
                &[current.clone(), new.clone(), job.clone()],
                || -> ColorizerResult<()> {
                    fs::write(root.resolve(&current)?, b"partial")?;
                    fs::write(root.resolve(&new)?, b"new layer")?;
                    fs::write(root.resolve(&job)?, b"new request")?;
                    fs::write(root.named("project.json")?, b"next project")?;
                    fs::write(
                        root.named("project.intent.json")?,
                        b"unfinished project intent",
                    )?;
                    panic!("simulated interruption before completion");
                },
            );
        }));
        assert!(interrupted.is_err());
        assert!(root.named(INTENT).unwrap().exists());
        recover(&root).unwrap();
        assert_eq!(
            fs::read(root.resolve(&current).unwrap()).unwrap(),
            b"approved"
        );
        assert_eq!(
            fs::read(root.named("project.json").unwrap()).unwrap(),
            b"prior project"
        );
        assert!(!root.resolve(&new).unwrap().exists());
        assert!(!root.resolve(&job).unwrap().exists());
        assert!(!root.named("project.intent.json").unwrap().exists());
        assert!(!root.named(INTENT).unwrap().exists());
        assert!(
            !fs::read_dir(root.path()).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(PREFIX))
        );
    }

    #[test]
    fn completed_transaction_survives_recovery_and_cannot_touch_originals() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let relative = RelativeWorkPath::new("rendered/page.png").unwrap();
        with_artifact_transaction(&root, &lock, std::slice::from_ref(&relative), || {
            fs::write(root.resolve(&relative)?, b"completed")?;
            Ok(())
        })
        .unwrap();
        recover(&root).unwrap();
        assert_eq!(
            fs::read(root.resolve(&relative).unwrap()).unwrap(),
            b"completed"
        );
        let result: ColorizerResult<()> = with_artifact_transaction(
            &root,
            &lock,
            &[RelativeWorkPath::new("originals/page.png").unwrap()],
            || panic!("immutable source must be rejected before the action"),
        );
        assert!(matches!(result, Err(ColorizerError::InvalidPath(_))));
    }
    #[test]
    fn preparation_journal_only_enrolls_new_request_and_prompt_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let lock = root.lock().unwrap();
        let id = Sha256Digest::from_bytes(b"retained");
        for suffix in ["json", "prompt.json", "attempts.json"] {
            let path = RelativeWorkPath::new(format!("jobs/job-{id}.{suffix}")).unwrap();
            if suffix != "attempts.json" {
                fs::write(root.resolve(&path).unwrap(), b"retained").unwrap();
            }
            let result: ColorizerResult<()> =
                with_artifact_transaction(&root, &lock, std::slice::from_ref(&path), || {
                    panic!("must reject before publication")
                });
            assert!(matches!(result, Err(ColorizerError::InvalidPath(_))));
        }
    }
}
