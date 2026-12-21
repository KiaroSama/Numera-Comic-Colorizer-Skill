use super::*;

mod rollback_folders_tests;

#[cfg(windows)]
#[test]
fn windows_profile_lock_requires_stable_directory_identity() -> InstallResult<()> {
    let temp = tempfile::tempdir()?;
    let expected = normalize_root(&temp.path().join("LOCKS"))?;
    fs::create_dir(expected.with_file_name("locks"))?;
    let actual = normalize_root(&expected)?;
    assert_ne!(actual, expected);
    assert_eq!(
        verify_lock_dir(expected.clone(), actual.clone(), true)?,
        actual
    );
    assert!(matches!(
        verify_lock_dir(expected.clone(), actual, false),
        Err(InstallError::UnsafePath(_))
    ));

    let other = temp.path().join("other");
    fs::create_dir(&other)?;
    assert!(matches!(
        verify_lock_dir(expected, normalize_root(&other)?, true),
        Err(InstallError::UnsafePath(_))
    ));
    Ok(())
}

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
    assert!(matches!(
        tx.publish(&BTreeSet::new()),
        Err(InstallError::Changed(_))
    ));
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
fn a_copied_terminal_marker_cannot_discard_a_pending_backup() -> InstallResult<()> {
    for marker in [COMMITTED, ROLLED_BACK] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let tx = interrupted_fixture(&root);
        fs::rename(root.join("a.txt"), tx.backup(0))?;
        let pending = tx.dir().join(PENDING);
        let terminal = tx.dir().join(marker);
        let bytes = fs::read(&pending)?;
        fs::copy(&pending, &terminal)?;
        for _ in 0..2 {
            assert!(matches!(recover(&root), Err(InstallError::Invalid(_))));
            assert_eq!(fs::read(&pending)?, bytes);
            assert_eq!(fs::read(&terminal)?, bytes);
            assert_eq!(fs::read(tx.backup(0))?, b"v1");
            assert_eq!(fs::read(tx.stage(0))?, b"v2");
            assert!(!root.join("a.txt").exists());
        }
        fs::rename(terminal, root.join("saved.json"))?;
        recover(&root)?;
        recover(&root)?;
        assert_restored(&root);
        assert_eq!(fs::read(root.join("saved.json"))?, bytes);
    }
    Ok(())
}

fn published_fixture(root: &Path) -> InstallResult<Transaction<'_>> {
    let tx = interrupted_fixture(root);
    fs::write(tx.stage(1), b"new")?;
    for (i, swap) in tx.journal.swaps.iter().enumerate() {
        tx.publish_one(i, swap)?;
    }
    Ok(tx)
}

#[test]
fn a_changed_backup_stops_cleanup_before_any_copy_is_removed() -> InstallResult<()> {
    for alias in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let tx = published_fixture(&root)?;
        let pending = tx.dir().join(PENDING);
        let committed = tx.dir().join(COMMITTED);
        let bytes = fs::read(&pending)?;
        if alias {
            fs::hard_link(&pending, &committed)?;
        } else {
            fs::rename(&pending, &committed)?;
        }
        fs::write(tx.backup(2), b"saved edit")?;
        for _ in 0..2 {
            assert!(matches!(recover(&root), Err(InstallError::Changed(p)) if p == tx.backup(2)));
            assert_eq!(fs::read(&committed)?, bytes);
            if alias {
                assert_eq!(fs::read(&pending)?, bytes);
            }
            assert_eq!(fs::read(tx.backup(0))?, b"v1");
            assert_eq!(fs::read(tx.stage(0))?, b"v2");
            assert_eq!(fs::read(tx.backup(2))?, b"saved edit");
            assert_eq!(fs::read(tx.stage(2))?, b"manifest v2");
        }
        fs::rename(tx.backup(2), root.join("saved.txt"))?;
        // A previous cleanup may already have removed a complete pair.
        fs::remove_file(tx.backup(0))?;
        fs::remove_file(tx.stage(0))?;
        recover(&root)?;
        recover(&root)?;
        assert!(!tx.dir().exists());
        assert_eq!(fs::read(root.join("saved.txt"))?, b"saved edit");
        assert_eq!(fs::read(root.join("a.txt"))?, b"v2");
        assert_eq!(fs::read(root.join(OWNERSHIP_MANIFEST))?, b"manifest v2");
    }
    Ok(())
}

#[test]
fn cleanup_keeps_the_last_backup_after_destination_loss_or_replacement() -> InstallResult<()> {
    for missing in [true, false] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let tx = published_fixture(&root)?;
        fs::rename(tx.dir().join(PENDING), tx.dir().join(COMMITTED))?;
        // Earlier cleanup could stop after unlinking the stage but before removing its backup.
        fs::remove_file(tx.stage(0))?;
        let target = root.join("a.txt");
        if missing {
            fs::remove_file(&target)?;
        } else {
            fs::write(&target, b"edited")?;
        }
        for _ in 0..2 {
            assert!(matches!(recover(&root), Err(InstallError::Changed(p)) if p == target));
            assert_eq!(fs::read(tx.backup(0))?, b"v1");
            assert_eq!(fs::read(tx.backup(1))?, b"original");
            assert!(tx.dir().join(COMMITTED).exists());
        }
        if !missing {
            fs::rename(&target, root.join("notes.txt"))?;
        }
        fs::write(&target, b"v2")?;
        recover(&root)?;
        recover(&root)?;
        assert!(!tx.dir().exists());
        assert_eq!(fs::read(target)?, b"v2");
        if !missing {
            assert_eq!(fs::read(root.join("notes.txt"))?, b"edited");
        }
    }
    Ok(())
}

#[test]
fn cleanup_requires_a_real_link_for_a_surviving_alias() -> InstallResult<()> {
    for marker in [COMMITTED, ROLLED_BACK] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let target = root.join("a.txt");
        let (tx, expected) = if marker == COMMITTED {
            (published_fixture(&root)?, b"v2")
        } else {
            (interrupted_fixture(&root), b"v1")
        };
        let alias = if marker == COMMITTED {
            tx.stage(0)
        } else {
            tx.backup(0)
        };
        fs::rename(tx.dir().join(PENDING), tx.dir().join(marker))?;
        if marker == COMMITTED {
            fs::remove_file(&alias)?;
        }
        fs::copy(&target, &alias)?;
        for _ in 0..2 {
            assert!(matches!(recover(&root), Err(InstallError::Changed(_))));
            assert_eq!(fs::read(&target)?, expected);
            assert_eq!(fs::read(&alias)?, expected);
            assert!(tx.dir().join(marker).exists());
            assert_eq!(fs::read(tx.backup(0))?, b"v1");
            assert_eq!(fs::read(tx.stage(0))?, b"v2");
        }
        fs::rename(&alias, root.join("saved.txt"))?;
        fs::hard_link(&target, &alias)?;
        recover(&root)?;
        recover(&root)?;
        assert!(!tx.dir().exists());
        assert_eq!(fs::read(&target)?, expected);
        assert_eq!(fs::read(root.join("saved.txt"))?, expected);
    }
    Ok(())
}

#[test]
fn a_rollback_conflict_preserves_the_other_published_files() -> InstallResult<()> {
    for changed_backup in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let tx = published_fixture(&root)?;
        let target = root.join("a.txt");
        if changed_backup {
            fs::write(tx.backup(0), b"edited")?;
        } else {
            fs::remove_file(&target)?;
            fs::write(&target, b"v2")?;
        }
        let conflict = if changed_backup {
            tx.backup(0)
        } else {
            target.clone()
        };
        for _ in 0..2 {
            assert!(matches!(recover(&root), Err(InstallError::Changed(p)) if p == conflict));
            assert_eq!(fs::read(&target)?, b"v2");
            assert_eq!(fs::read(root.join("b.txt"))?, b"new");
            assert_eq!(fs::read(tx.backup(1))?, b"original");
            assert_eq!(fs::read(root.join(OWNERSHIP_MANIFEST))?, b"manifest v2");
            assert_eq!(fs::read(tx.backup(2))?, b"manifest v1");
            assert!(tx.dir().join(PENDING).exists());
        }
        let saved = root.join("saved.txt");
        if changed_backup {
            fs::rename(tx.backup(0), &saved)?;
            fs::write(tx.backup(0), b"v1")?;
        } else {
            fs::rename(target, &saved)?;
        }
        recover(&root)?;
        recover(&root)?;
        assert_restored(&root);
        let expected: &[u8] = if changed_backup { b"edited" } else { b"v2" };
        assert_eq!(fs::read(saved)?, expected);
    }
    Ok(())
}

#[test]
fn legacy_update_recovers_a_moved_stage_with_a_matching_backup() -> InstallResult<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let tx = interrupted_fixture(&root);
    let legacy = serde_json::json!({
        "ownership": OWNERSHIP_MARKER, "swaps": tx.journal.swaps,
        "create_dirs": [], "retire_dirs": []
    });
    fs::write(tx.dir().join(PENDING), serde_json::to_vec(&legacy)?)?;
    fs::rename(root.join("a.txt"), tx.backup(0))?;
    fs::rename(tx.stage(0), root.join("a.txt"))?;
    recover(&root)?;
    recover(&root)?;
    assert_restored(&root);
    Ok(())
}

#[test]
fn unsupported_links_fail_before_the_journal_goes_live() -> InstallResult<()> {
    for uninstall in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let manifest = root.join(OWNERSHIP_MANIFEST);
        fs::write(&manifest, b"old")?;
        let journal = || Journal {
            ownership: OWNERSHIP_MARKER.into(),
            linked_staging: true,
            swaps: vec![Swap {
                relpath: OWNERSHIP_MANIFEST.into(),
                before: Some(digest(b"old")),
                after: (!uninstall).then(|| digest(b"new")),
            }],
            create_dirs: vec![],
            retire_dirs: vec![],
        };
        let attempt = Transaction::begin_with_link(&root, journal(), |_, _| {
            Err(io::ErrorKind::Unsupported.into())
        });
        if cfg!(windows) && uninstall {
            attempt?.publish(&BTreeSet::new())?;
            assert!(!manifest.exists());
        } else {
            assert!(
                matches!(attempt, Err(InstallError::HardLink(e)) if e.kind() == io::ErrorKind::Unsupported)
            );
            assert_eq!(fs::read(&manifest)?, b"old");
            assert_eq!(fs::read_dir(&root)?.count(), 1);
            let retry = Transaction::begin(&root, journal())?;
            if !uninstall {
                fs::write(retry.stage(0), b"new")?;
            }
            retry.publish(&BTreeSet::new())?;
            if uninstall {
                assert!(!manifest.exists());
            } else {
                assert_eq!(fs::read(&manifest)?, b"new");
            }
        }
        assert!(!root.join(TRANSACTION_DIR).exists());
    }
    Ok(())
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
fn saving_an_in_place_edit_outside_the_target_allows_pending_rollback() -> InstallResult<()> {
    let temp = tempfile::tempdir()?;
    let parent = temp.path().canonicalize()?;
    let root = parent.join("installed");
    fs::create_dir(&root)?;
    let tx = interrupted_fixture(&root);
    tx.publish_one(0, &tx.journal.swaps[0])?;
    let target = root.join("a.txt");
    fs::write(&target, b"personal edit")?;
    assert_eq!(fs::read(tx.stage(0))?, b"personal edit");
    for _ in 0..2 {
        assert!(matches!(recover(&root), Err(InstallError::Changed(p)) if p == target));
        assert_eq!(fs::read(&target)?, b"personal edit");
        assert_eq!(fs::read(tx.backup(0))?, b"v1");
        assert!(tx.dir().join(PENDING).is_file());
    }

    let saved = parent.join("saved.txt");
    fs::rename(&target, &saved)?;
    recover(&root)?;
    recover(&root)?;
    assert_restored(&root);
    assert_eq!(fs::read(saved)?, b"personal edit");
    Ok(())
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
    retry.publish(&BTreeSet::new()).unwrap();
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
    tx.publish(&BTreeSet::new()).unwrap();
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
fn cleanup_keeps_its_terminal_marker_until_unrecognized_files_are_resolved() -> InstallResult<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let tx = interrupted_fixture(&root);
    fs::write(tx.stage(1), b"new")?;
    let directory = tx.dir();
    fs::write(directory.join("user-notes.md"), b"preserve these notes")?;
    assert!(tx.publish(&BTreeSet::new()).is_err());
    assert!(directory.join(COMMITTED).is_file());
    assert_eq!(
        fs::read(directory.join("user-notes.md"))?,
        b"preserve these notes"
    );
    assert_eq!(fs::read(root.join("a.txt"))?, b"v2");
    assert!(recover(&root).is_err());
    assert!(directory.join(COMMITTED).is_file());
    assert_eq!(fs::read(directory.join("b0"))?, b"v1");
    assert_eq!(fs::read(directory.join("s0"))?, b"v2");
    fs::remove_file(directory.join("user-notes.md"))?;
    recover(&root)?;
    assert!(!directory.exists());
    assert_eq!(fs::read(root.join("a.txt"))?, b"v2");
    Ok(())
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

#[test]
fn pending_journals_cannot_exceed_the_recovery_reader_limit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut journal = Journal {
        ownership: OWNERSHIP_MARKER.into(),
        linked_staging: true,
        swaps: vec![Swap {
            relpath: OWNERSHIP_MANIFEST.into(),
            before: None,
            after: None,
        }],
        create_dirs: vec![],
        retire_dirs: vec![],
    };
    let limit = crate::inventory::MAX_METADATA_BYTES;
    assert!(crate::inventory::check_metadata_size(limit).is_ok());
    assert!(crate::inventory::check_metadata_size(limit + 1).is_err());
    journal.create_dirs.push("x".repeat(limit as usize));
    assert!(matches!(
        Transaction::begin(root, journal),
        Err(InstallError::Invalid(
            "installer metadata exceeds its size limit"
        ))
    ));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}
