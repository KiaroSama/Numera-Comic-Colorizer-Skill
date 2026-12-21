use crate::{
    ColorizerError, ColorizerResult, Project, Sha256Digest, WorkRoot, WorkspaceLock,
    verify_originals_immutable,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const PROJECT: &str = "project.json";
const INTENT: &str = "project.intent.json";

#[derive(Serialize, Deserialize)]
struct Intent {
    previous_sha256: Option<Sha256Digest>,
    next_sha256: Sha256Digest,
    next: Project,
}

/// Publish a file through a unique sibling, then sync its directory where supported.
/// The caller validates the destination and holds the appropriate workspace lock.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> ColorizerResult<()> {
    atomic_write_with(path, |file| Ok(file.write_all(bytes)?))
}

/// Stream a file into the same atomic publication path as a byte slice.
pub fn atomic_write_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> ColorizerResult<()>,
) -> ColorizerResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| ColorizerError::InvalidPath("path has no parent".into()))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    sync_dir(parent)?;
    Ok(())
}

fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn read(path: &Path) -> ColorizerResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn preserves_source(previous: &Project, next: &Project) -> bool {
    previous.project_id == next.project_id
        && previous.created_utc == next.created_utc
        && previous.source_spec == next.source_spec
        && previous.reading_direction == next.reading_direction
        && previous.omitted_input_entries == next.omitted_input_entries
        && previous.pages.len() == next.pages.len()
        && previous.pages.iter().zip(&next.pages).all(|(a, b)| {
            a.page_id == b.page_id
                && a.source_order == b.source_order
                && a.display_name == b.display_name
                && a.original_relpath == b.original_relpath
                && a.original_sha256 == b.original_sha256
                && a.canonical_relpath == b.canonical_relpath
                && a.canonical_sha256 == b.canonical_sha256
                && a.width == b.width
                && a.height == b.height
                && a.bit_depth == b.bit_depth
                && a.has_alpha == b.has_alpha
                && a.exif_orientation == b.exif_orientation
                && a.icc_policy == b.icc_policy
                && a.pdf_transform == b.pdf_transform
                && a.is_spread == b.is_spread
            // Classification, color ratio and mask, layer, render and review revisions can change.
        })
}

fn recover(root: &WorkRoot) -> ColorizerResult<()> {
    let intent_path = root.named(INTENT)?;
    let Some(bytes) = read(&intent_path)? else {
        return Ok(());
    };
    let intent: Intent = serde_json::from_slice(&bytes)?;
    intent.next.validate()?;
    let next_bytes = serde_json::to_vec(&intent.next)?;
    if Sha256Digest::from_bytes(&next_bytes) != intent.next_sha256 {
        return Err(ColorizerError::DigestMismatch(INTENT.into()));
    }
    let dest = root.named(PROJECT)?;
    let current = read(&dest)?;
    let current_digest = current.as_deref().map(Sha256Digest::from_bytes);
    verify_originals_immutable(root, &intent.next)?;
    if current_digest.as_ref() != Some(&intent.next_sha256) {
        if current_digest != intent.previous_sha256 {
            return Err(ColorizerError::Conflict(
                "journal base no longer matches project".into(),
            ));
        }
        if let Some(current) = current {
            let prior: Project = serde_json::from_slice(&current)?;
            if !preserves_source(&prior, &intent.next)
                || prior.revision.checked_add(1) != Some(intent.next.revision)
            {
                return Err(ColorizerError::Conflict(
                    "journal changes immutable source or skips revision".into(),
                ));
            }
        } else if intent.next.revision != 1 {
            return Err(ColorizerError::Conflict(
                "initial journal revision must be 1".into(),
            ));
        }
        atomic_write(&dest, &next_bytes)?;
    }
    fs::remove_file(intent_path)?;
    sync_dir(root.path())?;
    Ok(())
}

pub fn load_project_unlocked(root: &WorkRoot) -> ColorizerResult<Project> {
    crate::artifacts::recover(root)?;
    recover(root)?;
    let bytes = read(&root.named(PROJECT)?)?
        .ok_or_else(|| ColorizerError::MissingArtifact(PROJECT.into()))?;
    let project: Project = serde_json::from_slice(&bytes)?;
    project.validate()?;
    verify_originals_immutable(root, &project)?;
    Ok(project)
}

pub fn load_project(root: &WorkRoot) -> ColorizerResult<Project> {
    let _lock = root.lock()?;
    load_project_unlocked(root)
}

pub fn commit_project(root: &WorkRoot, next: &Project) -> ColorizerResult<Project> {
    let lock = root.lock()?;
    crate::artifacts::recover(root)?;
    commit_project_with_lock(root, next, &lock)
}

/// Commit while retaining an existing project lock across related artifact changes.
pub fn commit_project_with_lock(
    root: &WorkRoot,
    next: &Project,
    lock: &WorkspaceLock,
) -> ColorizerResult<Project> {
    root.validate_lock(lock)?;
    recover(root)?;
    next.validate()?;
    let current = read(&root.named(PROJECT)?)?;
    if let Some(bytes) = &current {
        let prior: Project = serde_json::from_slice(bytes)?;
        prior.validate()?;
        if prior.revision != next.revision {
            return Err(ColorizerError::StaleRevision {
                expected: prior.revision,
                actual: next.revision,
            });
        }
        if !preserves_source(&prior, next) {
            return Err(ColorizerError::Conflict(
                "immutable source metadata changed".into(),
            ));
        }
    } else if next.revision != 0 {
        return Err(ColorizerError::StaleRevision {
            expected: 0,
            actual: next.revision,
        });
    }
    verify_originals_immutable(root, next)?;
    let mut updated = next.clone();
    updated.revision = next
        .revision
        .checked_add(1)
        .ok_or_else(|| ColorizerError::BudgetExhausted("project revisions".into()))?;
    updated.updated_utc = crate::document::now()?;
    let next_sha256 = Sha256Digest::from_bytes(&serde_json::to_vec(&updated)?);
    let intent = Intent {
        previous_sha256: current.as_deref().map(Sha256Digest::from_bytes),
        next_sha256,
        next: updated.clone(),
    };
    atomic_write(&root.named(INTENT)?, &serde_json::to_vec(&intent)?)?;
    recover(root)?;
    Ok(updated)
}
