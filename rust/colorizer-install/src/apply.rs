use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::inventory::{
    SKILL_FILES, asset_path, check_metadata_size, checked, current_digest, digest, digest_file,
    inventory, metadata, normalize_root, read_metadata, required_commands, unique_paths,
    valid_digest,
};
use crate::transaction::{Journal, Swap, Transaction, lock, recover};
use crate::{
    InstallConflict, InstallError, InstallMode, InstallPlan, InstallPreview, InstallReceipt,
    InstallResult, OWNERSHIP_MANIFEST, OWNERSHIP_MARKER, OwnedFileRecord, OwnershipManifest,
    PluginFormat,
};

pub fn default_install_path(user_path: Option<&Path>) -> PathBuf {
    if let Some(path) = user_path {
        return path.to_owned();
    }
    #[cfg(windows)]
    return PathBuf::from(r"G:\Program Files\Numera Comic Colorizer Skill");
    #[cfg(not(windows))]
    std::env::var_os("HOME").map_or_else(
        || PathBuf::from("numera-comic-colorizer"),
        |home| PathBuf::from(home).join(".local/share/numera-comic-colorizer"),
    )
}

/// Snapshot the package and target. A pending transaction is recovered under an exclusive lock.
pub fn plan_install(
    source_root: &Path,
    target_root: &Path,
    format: PluginFormat,
    mode: InstallMode,
    assets: Option<&[String]>,
    allow_overwrite_modified: bool,
) -> InstallResult<InstallPlan> {
    plan_with_lock(
        source_root,
        target_root,
        format,
        mode,
        assets,
        allow_overwrite_modified,
        lock,
    )
}

fn plan_with_lock(
    source_root: &Path,
    target_root: &Path,
    format: PluginFormat,
    mode: InstallMode,
    assets: Option<&[String]>,
    allow_overwrite_modified: bool,
    lock_target: impl FnOnce(&Path) -> InstallResult<File>,
) -> InstallResult<InstallPlan> {
    let mut plan = collect_inputs(
        source_root,
        target_root,
        format,
        mode,
        assets,
        allow_overwrite_modified,
    )?;
    let _lock = lock_target(&plan.target_root)?;
    recover(&plan.target_root)?;
    let previous = manifest(&plan.target_root)?;
    plan.previous_manifest_sha256 = previous.as_ref().map(|(hash, _)| hash.clone());
    plan.missing_owned = inspect(&plan, previous.as_ref().map(|(_, manifest)| manifest))?.1;
    Ok(plan)
}

fn collect_inputs(
    source_root: &Path,
    target_root: &Path,
    format: PluginFormat,
    mode: InstallMode,
    assets: Option<&[String]>,
    allow_overwrite_modified: bool,
) -> InstallResult<InstallPlan> {
    let target_root = normalize_root(target_root)?;
    let source_root = if mode == InstallMode::Uninstall {
        None
    } else {
        let source = normalize_root(source_root)?;
        if source.starts_with(&target_root) || target_root.starts_with(&source) {
            return Err(InstallError::Invalid(
                "source and installation roots may not overlap",
            ));
        }
        Some(source)
    };
    let bundled = assets.is_none();
    let assets = if let Some(root) = &source_root {
        inventory(root, format, assets)?
    } else {
        Vec::new()
    };
    Ok(InstallPlan {
        source_root,
        bundled,
        target_root,
        mode,
        format,
        assets,
        allow_overwrite_modified,
        previous_manifest_sha256: None,
        missing_owned: BTreeSet::new(),
    })
}

/// Inspect without creating a lock, changing the target or recovering old work.
/// This is an advisory snapshot. Applying changes always takes a new locked plan.
pub fn preview_install(
    source_root: &Path,
    target_root: &Path,
    format: Option<PluginFormat>,
    mode: InstallMode,
    allow_overwrite_modified: bool,
) -> InstallResult<InstallPreview> {
    let root = normalize_root(target_root)?;
    let ensure_idle = || {
        if metadata(&root.join(crate::types::TRANSACTION_DIR))?.is_some() {
            return Err(InstallError::Invalid(
                "pending transaction requires recovery before preview",
            ));
        }
        Ok(())
    };
    ensure_idle()?;
    let prior = manifest(&root)?;
    let previous = prior.as_ref().map(|(_, item)| item);
    let format = if mode == InstallMode::Uninstall {
        let old = previous.ok_or(InstallError::Invalid(
            "target has no installation to uninstall",
        ))?;
        format.unwrap_or(old.format)
    } else {
        format.ok_or(InstallError::Invalid("missing plugin format"))?
    };
    let plan = collect_inputs(
        source_root,
        &root,
        format,
        mode,
        None,
        allow_overwrite_modified,
    )?;
    let mut preview = InstallPreview {
        mode,
        format,
        write: vec![],
        remove: vec![],
    };
    for swap in inspect(&plan, previous)?.0 {
        if swap.after.is_some() {
            preview.write.push(swap.relpath);
        } else {
            preview.remove.push(swap.relpath);
        }
    }
    ensure_idle()?;
    if manifest(&root)? != prior {
        return Err(InstallError::Changed(root.join(OWNERSHIP_MANIFEST)));
    }
    Ok(preview)
}

/// Recover pending changes before reading the installed format; no source bundle is needed.
pub fn plan_uninstall(target_root: &Path) -> InstallResult<InstallPlan> {
    let target_root = normalize_root(target_root)?;
    let _lock = lock(&target_root)?;
    recover(&target_root)?;
    let (hash, previous) = manifest(&target_root)?.ok_or(InstallError::Invalid(
        "target has no installation to uninstall",
    ))?;
    let mut plan = InstallPlan {
        source_root: None,
        bundled: false,
        target_root,
        mode: InstallMode::Uninstall,
        format: previous.format,
        assets: Vec::new(),
        allow_overwrite_modified: false,
        previous_manifest_sha256: Some(hash),
        missing_owned: BTreeSet::new(),
    };
    plan.missing_owned = inspect(&plan, Some(&previous))?.1;
    Ok(plan)
}

pub fn apply_install(plan: &InstallPlan) -> InstallResult<InstallReceipt> {
    apply(plan, InstallMode::Install, lock)
}

pub fn apply_update(plan: &InstallPlan) -> InstallResult<InstallReceipt> {
    apply(plan, InstallMode::Update, lock)
}

pub fn apply_uninstall(plan: &InstallPlan) -> InstallResult<InstallReceipt> {
    apply(plan, InstallMode::Uninstall, lock)
}

/// Run the installer against a newly allocated fixture target with private OS locks.
/// The caller can seed the target and inspect it before the returned directory is dropped.
#[cfg(feature = "verification")]
pub fn install_to_temporary_target(
    source: &Path,
    parent: &Path,
    format: PluginFormat,
    prepare: impl FnOnce(&Path) -> std::io::Result<()>,
) -> InstallResult<tempfile::TempDir> {
    let target = tempfile::tempdir_in(parent)?;
    let locks = tempfile::tempdir_in(parent)?;
    prepare(target.path())?;
    let lock_target = |path: &Path| crate::transaction::lock_in(path, locks.path());
    let plan = plan_with_lock(
        source,
        target.path(),
        format,
        InstallMode::Install,
        None,
        false,
        lock_target,
    )?;
    apply(&plan, InstallMode::Install, lock_target)?;
    locks.close()?;
    Ok(target)
}

fn apply(
    plan: &InstallPlan,
    mode: InstallMode,
    lock_target: impl FnOnce(&Path) -> InstallResult<File>,
) -> InstallResult<InstallReceipt> {
    if plan.mode != mode {
        return Err(InstallError::Invalid(
            "plan mode does not match the requested operation",
        ));
    }
    let root = &plan.target_root;
    if &normalize_root(root)? != root {
        return Err(InstallError::UnsafePath(root.clone()));
    }
    let _lock = lock_target(root)?;
    recover(root)?;
    let previous = manifest(root)?;
    if previous.as_ref().map(|(hash, _)| hash) != plan.previous_manifest_sha256.as_ref() {
        return Err(InstallError::Changed(root.join(OWNERSHIP_MANIFEST)));
    }
    let previous = previous.as_ref().map(|(_, manifest)| manifest);
    let (mut swaps, missing_owned) = inspect(plan, previous)?;
    let (created_dirs, create_dirs, retire_dirs) = directories(root, &plan.assets, previous)?;
    let manifest_bytes = if mode == InstallMode::Uninstall {
        None
    } else {
        let bytes = serde_json::to_vec_pretty(&OwnershipManifest {
            schema_version: 1,
            ownership: OWNERSHIP_MARKER.to_owned(),
            format: plan.format,
            files: plan.assets.clone(),
            created_dirs,
        })?;
        check_metadata_size(bytes.len() as u64)?;
        Some(bytes)
    };
    let next_hash = manifest_bytes.as_deref().map(digest);
    let receipt = InstallReceipt {
        recorded_utc: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(InstallError::Timestamp)?,
        mode,
        format: plan.format,
        target_root: root.clone(),
        installed: plan
            .assets
            .iter()
            .map(|item| item.relpath.clone())
            .collect(),
        removed: swaps
            .iter()
            .filter(|swap| swap.after.is_none())
            .map(|swap| swap.relpath.clone())
            .collect(),
        manifest_sha256: next_hash.clone(),
    };
    if swaps.is_empty() && next_hash == plan.previous_manifest_sha256 {
        return Ok(receipt);
    }
    swaps.push(Swap {
        relpath: OWNERSHIP_MANIFEST.into(),
        before: plan.previous_manifest_sha256.clone(),
        after: next_hash,
    });
    fs::create_dir_all(root)?;
    let tx = Transaction::begin(
        root,
        Journal {
            ownership: OWNERSHIP_MARKER.into(),
            linked_staging: true,
            swaps,
            create_dirs,
            retire_dirs,
        },
    )?;
    if let Err(error) = stage(plan, &tx, manifest_bytes.as_deref()) {
        return tx.abort(error);
    }
    tx.publish(&missing_owned)?;
    Ok(receipt)
}

fn manifest(root: &Path) -> InstallResult<Option<(String, OwnershipManifest)>> {
    checked(root, OWNERSHIP_MANIFEST, false)?
        .map(|path| {
            let bytes = read_metadata(&path)?;
            Ok((digest(&bytes), parse_manifest(&bytes)?))
        })
        .transpose()
}

pub(crate) fn parse_manifest(bytes: &[u8]) -> InstallResult<OwnershipManifest> {
    let manifest: OwnershipManifest = serde_json::from_slice(bytes)?;
    if manifest.schema_version != 1 || manifest.ownership != OWNERSHIP_MARKER {
        return Err(InstallError::Invalid("unrecognized ownership manifest"));
    }
    unique_paths(manifest.files.iter().map(|item| item.relpath.as_str()))?;
    if manifest
        .files
        .iter()
        .any(|item| item.ownership != OWNERSHIP_MARKER || !valid_digest(&item.sha256))
    {
        return Err(InstallError::Invalid(
            "ownership manifest contains an invalid file record",
        ));
    }
    let valid_dirs = parent_paths(&manifest.files);
    let mut unique = BTreeSet::new();
    for dir in &manifest.created_dirs {
        asset_path(dir)?;
        if !valid_dirs.contains(dir.as_str()) || !unique.insert(dir) {
            return Err(InstallError::Invalid(
                "ownership manifest contains an invalid directory",
            ));
        }
    }
    Ok(manifest)
}

fn inspect(
    plan: &InstallPlan,
    previous: Option<&OwnershipManifest>,
) -> InstallResult<(Vec<Swap>, BTreeSet<String>)> {
    if plan.mode == InstallMode::Uninstall && plan.allow_overwrite_modified {
        return Err(InstallError::Invalid(
            "uninstall cannot overwrite modified files",
        ));
    }
    match (plan.mode, previous) {
        (InstallMode::Install, Some(_)) => {
            return Err(InstallError::Invalid(
                "target already has an installation; use update",
            ));
        }
        (InstallMode::Update, None) => {
            return Err(InstallError::Invalid(
                "target has no installation; use install",
            ));
        }
        (InstallMode::Uninstall, None) => {
            return Err(InstallError::Invalid(
                "target has no installation to uninstall",
            ));
        }
        (_, Some(old)) if old.format != plan.format => {
            return Err(InstallError::Invalid(
                "plugin format differs from the installed format",
            ));
        }
        _ => {}
    }
    let old_files: std::collections::BTreeMap<_, _> = previous
        .into_iter()
        .flat_map(|old| &old.files)
        .map(|item| (item.relpath.as_str(), item))
        .collect();
    let new_files: std::collections::BTreeMap<_, _> = plan
        .assets
        .iter()
        .map(|item| (item.relpath.as_str(), item))
        .collect();
    if plan.bundled
        && plan.mode == InstallMode::Update
        && SKILL_FILES
            .iter()
            .chain(plan.format.entry_points())
            .chain(required_commands(plan.format))
            .map(|name| plan.format.destination(name))
            .any(|name| old_files.contains_key(name) && !new_files.contains_key(name))
    {
        return Err(InstallError::Invalid(
            "the update would remove a required skill, command or host entry point",
        ));
    }
    let paths: BTreeSet<_> = old_files.keys().chain(new_files.keys()).copied().collect();
    unique_paths(paths.iter().copied())?;
    let mut swaps = Vec::new();
    let mut conflicts = Vec::new();
    let mut missing_owned = BTreeSet::new();
    for path in paths {
        let before = old_files.get(path);
        let after = new_files.get(path);
        let actual = current_digest(&plan.target_root, path)?;
        if let Some(file) = before {
            if plan.mode == InstallMode::Uninstall {
                if actual.is_none() {
                    missing_owned.insert(path.to_owned());
                    continue;
                }
                if plan.missing_owned.contains(path) {
                    return Err(InstallError::Changed(plan.target_root.join(path)));
                }
            }
            if actual.as_deref() != Some(file.sha256.as_str()) && !plan.allow_overwrite_modified {
                conflicts.push(InstallConflict::Modified {
                    relpath: path.to_owned(),
                    expected_sha256: file.sha256.clone(),
                    actual_sha256: actual.clone(),
                });
            }
        } else if actual.is_some() {
            conflicts.push(InstallConflict::Unowned {
                relpath: path.to_owned(),
            });
        }
        let after = after.map(|file| file.sha256.clone());
        #[cfg(unix)]
        if plan.format == PluginFormat::PortableBinary
            && plan.mode == InstallMode::Update
            && before.is_some()
            && plan.format.entry_points().contains(&path)
            && actual == after
            && after.is_some()
        {
            let target = checked(&plan.target_root, path, false)?
                .ok_or_else(|| InstallError::Changed(plan.target_root.join(path)))?;
            crate::inventory::require_owner_execute(
                &fs::metadata(target)?,
                "installed portable binary requires owner execute permission; restore its mode before updating",
            )?;
        }
        if actual != after {
            swaps.push(Swap {
                relpath: path.to_owned(),
                before: actual,
                after,
            });
        }
    }
    if !conflicts.is_empty() {
        return Err(InstallError::Conflicts(conflicts));
    }
    Ok((swaps, missing_owned))
}

fn parent_paths(files: &[OwnedFileRecord]) -> BTreeSet<&str> {
    files
        .iter()
        .flat_map(|file| {
            file.relpath
                .match_indices('/')
                .map(|(i, _)| &file.relpath[..i])
        })
        .collect()
}

fn directories(
    root: &Path,
    assets: &[OwnedFileRecord],
    previous: Option<&OwnershipManifest>,
) -> InstallResult<(Vec<String>, Vec<String>, Vec<String>)> {
    let needed = parent_paths(assets);
    let mut owned = BTreeSet::new();
    let mut retire = BTreeSet::new();
    for dir in previous.into_iter().flat_map(|old| &old.created_dirs) {
        if needed.contains(dir.as_str()) {
            owned.insert(dir.clone());
        } else {
            retire.insert(dir.clone());
        }
    }
    let mut create = Vec::new();
    for dir in needed {
        if checked(root, dir, true)?.is_none() {
            create.push(dir.to_owned());
            owned.insert(dir.to_owned());
        }
    }
    Ok((
        owned.into_iter().collect(),
        create,
        retire.into_iter().collect(),
    ))
}

fn stage(
    plan: &InstallPlan,
    tx: &Transaction<'_>,
    manifest_bytes: Option<&[u8]>,
) -> InstallResult<()> {
    for (i, swap) in tx.journal.swaps.iter().enumerate() {
        let Some(expected) = &swap.after else {
            continue;
        };
        if swap.after == swap.before {
            continue;
        }
        let path = tx.stage(i);
        if swap.relpath == OWNERSHIP_MANIFEST {
            let bytes = manifest_bytes.ok_or(InstallError::Invalid("missing staged manifest"))?;
            let mut file = File::create_new(&path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        } else {
            let source = plan
                .source_root
                .as_deref()
                .ok_or(InstallError::Invalid("missing source root"))?;
            if metadata(source)?.is_none() || normalize_root(source)? != source {
                return Err(InstallError::UnsafePath(source.to_owned()));
            }
            let path_in_bundle = if plan.bundled {
                plan.format.source(&swap.relpath)
            } else {
                std::borrow::Cow::Borrowed(swap.relpath.as_str())
            };
            let source = checked(source, &path_in_bundle, false)?
                .ok_or_else(|| InstallError::Changed(source.join(path_in_bundle.as_ref())))?;
            let mut source = File::open(source)?;
            #[cfg(unix)]
            let permissions = {
                let metadata = source.metadata()?;
                if plan.format == PluginFormat::PortableBinary
                    && plan.format.entry_points().contains(&swap.relpath.as_str())
                {
                    crate::inventory::require_owner_execute(
                        &metadata,
                        "portable binary source requires owner execute permission",
                    )?;
                }
                metadata.permissions()
            };
            let mut file = File::create_new(&path)?;
            std::io::copy(&mut source, &mut file)?;
            #[cfg(unix)]
            file.set_permissions(permissions)?;
            file.sync_all()?;
        }
        if digest_file(&path)? != *expected {
            return Err(InstallError::Changed(path));
        }
    }
    Ok(())
}
