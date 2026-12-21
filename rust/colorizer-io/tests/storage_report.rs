use colorizer_io::storage_report;
use colorizer_ir::WorkRoot;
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
    let guard = root.lock().unwrap();
    assert!(storage_report(&root).is_err());
    drop(guard);
    let lock = root.path().join("project.lock");
    let before = fs::read(&lock).unwrap();
    storage_report(&root).unwrap();
    assert_eq!(before, fs::read(lock).unwrap());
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
