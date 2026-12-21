use super::*;

fn planned(root: &Path) -> Transaction<'_> {
    let tx = Transaction::begin(
        root,
        Journal {
            ownership: OWNERSHIP_MARKER.into(),
            linked_staging: true,
            swaps: vec![Swap {
                relpath: OWNERSHIP_MANIFEST.into(),
                before: None,
                after: Some(digest(b"manifest")),
            }],
            create_dirs: vec!["first".into(), "first/nested".into(), "second".into()],
            retire_dirs: vec![],
        },
    )
    .unwrap();
    fs::write(tx.stage(0), b"manifest").unwrap();
    tx
}

#[test]
fn reg_rollback_folders_preserves_directories_created_by_another_writer() {
    for existing in ["first", "second"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let tx = planned(&root);
        fs::create_dir(root.join(existing)).unwrap();
        fs::create_dir(root.join("sibling")).unwrap();
        fs::write(root.join("sibling/note"), b"keep").unwrap();
        assert!(tx.publish(&BTreeSet::new()).is_err());
        assert!(root.join(existing).is_dir());
        let other = if existing == "first" {
            "second"
        } else {
            "first"
        };
        assert!(!root.join(other).exists());
        assert_eq!(fs::read(root.join("sibling/note")).unwrap(), b"keep");
        assert!(!root.join(TRANSACTION_DIR).exists());
    }
}

#[test]
fn reg_rollback_folders_recovery_keeps_ambiguous_directories_and_commit_succeeds() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let tx = planned(&root);
    fs::create_dir(root.join("second")).unwrap();
    drop(tx);
    recover(&root).unwrap();
    assert!(root.join("second").is_dir());
    assert!(!root.join(TRANSACTION_DIR).exists());
    assert!(!root.join(OWNERSHIP_MANIFEST).exists());
    fs::remove_dir(root.join("second")).unwrap();
    planned(&root).publish(&BTreeSet::new()).unwrap();
    assert!(root.join("first").is_dir());
    assert!(root.join("second").is_dir());
    assert!(root.join(OWNERSHIP_MANIFEST).is_file());
}

#[test]
fn reg_rollback_folders_replaced_live_directory_is_not_retired() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut tx = planned(&root);
    let path = root.join("first");
    fs::create_dir(&path).unwrap();
    tx.created_dirs
        .push(("first".into(), same_file::Handle::from_path(&path).unwrap()));
    fs::rename(&path, root.join("moved")).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(tx.abort::<()>(InstallError::Changed(path.clone())).is_err());
    assert!(path.is_dir());
    assert!(root.join("moved").is_dir());
    assert!(!root.join(TRANSACTION_DIR).exists());
}

#[test]
fn reg_missing_owned_reappearance_before_commit_retains_file_and_rolls_back() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let tx = planned(&root);
    fs::write(root.join("reappeared"), b"preserve").unwrap();
    let missing = BTreeSet::from(["reappeared".into()]);
    assert!(matches!(
        tx.publish(&missing),
        Err(InstallError::Changed(_))
    ));
    assert_eq!(fs::read(root.join("reappeared")).unwrap(), b"preserve");
    assert!(!root.join(OWNERSHIP_MANIFEST).exists());
    assert!(!root.join(TRANSACTION_DIR).exists());
}
