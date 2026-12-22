use colorizer_io::{storage_report, with_read_snapshot};
use colorizer_ir::{ColorizerError, WorkRoot};
use std::fs;

#[test]
fn counts_shared_sources_once_without_touching_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(dir.path()).unwrap();
    let original = root.path().join("originals/input.pdf");
    fs::write(&original, [1; 100]).unwrap();
    fs::hard_link(&original, root.path().join("source/copy.pdf")).unwrap();
    fs::create_dir(root.path().join("exports")).unwrap();
    fs::write(root.path().join("exports/delivery.pdf"), [2; 40]).unwrap();
    let report = storage_report(&root).unwrap();
    assert_eq!(report.logical_bytes, 240);
    assert_eq!(report.unique_bytes, Some(140));
    assert_eq!(report.proven_reclaimable_bytes, 0);
    assert_eq!(report.groups["sources"], 200);
    assert_eq!(report.groups["outputs"], 40);
    assert!(!root.path().join("project.lock").exists());
    assert!(!root.path().join(".import.lock").exists());
    let guard = root.lock().unwrap();
    assert!(storage_report(&root).is_err());
    drop(guard);
    let lock = root.path().join("project.lock");
    let before = fs::read(&lock).unwrap();
    storage_report(&root).unwrap();
    assert_eq!(before, fs::read(lock).unwrap());
}

#[test]
fn refuses_storage_snapshot_while_import_is_staging() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(dir.path()).unwrap();
    let lock_path = root.path().join(".import.lock");
    let import_lock = fs::File::create_new(&lock_path).unwrap();
    import_lock.lock().unwrap();
    assert!(!root.path().join("project.lock").exists());
    assert!(storage_report(&root).is_err());
    drop(import_lock);
    assert_eq!(storage_report(&root).unwrap().unique_bytes, Some(0));
    assert_eq!(fs::read(&lock_path).unwrap(), b"");
    assert!(!root.path().join("project.lock").exists());
}

#[test]
fn read_snapshot_holds_existing_locks_and_rejects_new_locks() {
    for name in [".import.lock", "project.lock"] {
        let dir = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(dir.path()).unwrap();
        let path = root.path().join(name);
        let result = with_read_snapshot(&root, || {
            fs::File::create_new(&path)?;
            Ok(())
        });
        assert!(matches!(result, Err(ColorizerError::Conflict(_))));
        let file = fs::File::options()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        with_read_snapshot(&root, || {
            assert!(matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)));
            Ok(())
        })
        .unwrap();
        file.try_lock().unwrap();
        drop(file);
        assert_eq!(fs::read(&path).unwrap(), b"");
    }
}

#[cfg(unix)]
#[test]
fn refuses_to_count_redirected_data() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(dir.path()).unwrap();
    fs::write(dir.path().join("outside"), [5; 12]).unwrap();
    std::os::unix::fs::symlink(dir.path(), root.path().join("jump")).unwrap();
    let report = storage_report(&root).unwrap();
    assert_eq!(report.logical_bytes, 0);
    assert_eq!(report.skipped_entries, 1);
    assert_eq!(report.unique_bytes, None);
}
