use colorizer_ir::*;
use std::fs;

fn project() -> Project {
    Project::new(
        "book",
        SourceSpec {
            kind: SourceKind::Folder,
            original_name: "chapter".into(),
            page_count: 0,
            chapter_metadata: None,
        },
        "0.1.0",
    )
    .unwrap()
}

#[test]
fn stale_revision_cannot_overwrite_current_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let initial = project();
    let stored = commit_project(&root, &initial).unwrap();
    assert_eq!(stored.revision, 1);
    assert!(matches!(
        commit_project(&root, &initial),
        Err(ColorizerError::StaleRevision { .. })
    ));
    assert_eq!(load_project(&root).unwrap().revision, 1);
}

#[test]
fn workspace_lock_contention_and_release() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let first = root.lock().unwrap();
    let other = root.clone();
    let locked =
        std::thread::spawn(move || matches!(other.lock(), Err(ColorizerError::LockHeld { .. })));
    assert!(locked.join().unwrap());
    drop(first);
    assert!(root.lock().is_ok());
}

#[test]
fn held_lock_can_commit_without_releasing_exclusive_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let lock = root.lock().unwrap();
    let current = commit_project_with_lock(&root, &project(), &lock).unwrap();
    assert_eq!(current.revision, 1);
    assert!(matches!(root.lock(), Err(ColorizerError::LockHeld(_))));
    let mut next = current.clone();
    next.status = ProjectStatus::InProgress;
    let next = commit_project_with_lock(&root, &next, &lock).unwrap();
    assert_eq!(next.revision, 2);
    assert_eq!(load_project_unlocked(&root).unwrap(), next);
    assert!(matches!(
        commit_project_with_lock(&root, &current, &lock),
        Err(ColorizerError::StaleRevision { .. })
    ));
}

#[test]
fn a_lock_for_another_workspace_cannot_authorize_a_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let first = WorkRoot::create(tmp.path().join("first")).unwrap();
    let second = WorkRoot::create(tmp.path().join("second")).unwrap();
    let lock = first.lock().unwrap();
    assert!(commit_project_with_lock(&second, &project(), &lock).is_err());
    assert!(!second.path().join("project.json").exists());
    assert!(!second.path().join("project.intent.json").exists());
    assert!(second.lock().is_ok());
}

#[test]
fn paths_and_digests_are_validated_on_deserialize() {
    for path in [
        "../bad",
        "C:/bad",
        "/bad",
        "a\\b",
        "a//b",
        "a/CON.png",
        "a/tail.",
    ] {
        assert!(RelativeWorkPath::new(path).is_err(), "{path}");
    }
    assert!(serde_json::from_str::<Sha256Digest>("\"deadbeef\"").is_err());
    let path = RelativeWorkPath::new("originals/فصل اول.png").unwrap();
    assert_eq!(path.as_str(), "originals/فصل اول.png");
    assert_eq!(
        Sha256Digest::from_bytes(b"abc").as_str(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn changed_original_bytes_refuse_load_and_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path().join("فصل one")).unwrap();
    let original = RelativeWorkPath::new("originals/صفحه one.png").unwrap();
    let canonical = RelativeWorkPath::new("source/p1.png").unwrap();
    let path = root.resolve(&original).unwrap();
    fs::write(&path, b"original").unwrap();
    let mut doc = project();
    doc.source_spec.page_count = 1;
    doc.pages.push(Page {
        page_id: PageId::new("p1").unwrap(),
        source_order: 0,
        display_name: "one.png".into(),
        original_relpath: original,
        original_sha256: Sha256Digest::from_bytes(b"original"),
        canonical_relpath: canonical,
        canonical_sha256: Sha256Digest::from_bytes(b"raster"),
        width: 1,
        height: 1,
        bit_depth: 8,
        has_alpha: false,
        exif_orientation: None,
        icc_policy: "srgb".into(),
        pdf_transform: None,
        is_spread: false,
        classification: PageClassification::Monochrome,
        color_pixel_ratio: 0.,
        mask_rev: None,
        layer_rev: None,
        rendered_rev: None,
        review_rev: None,
    });
    let stored = commit_project(&root, &doc).unwrap();
    fs::write(path, b"changed").unwrap();
    assert!(matches!(
        load_project(&root),
        Err(ColorizerError::DigestMismatch { .. })
    ));
    assert!(matches!(
        commit_project(&root, &stored),
        Err(ColorizerError::DigestMismatch { .. })
    ));
}

#[test]
fn four_levels_redact_payloads_in_both_formats_and_rotate() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let logger = RunLog::new(&root, 4096, 2).unwrap();
    for level in [
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warning,
        LogLevel::Error,
    ] {
        logger.write(level, "test", "token=secret123 Authorization: Bearer abc123 https://user:pw@example.com/x data:image/png;base64,aGVsbG8=", &[("password", "secret456")]).unwrap();
    }
    let dir = root.path().join("logs");
    let human = fs::read_to_string(dir.join("run.log")).unwrap();
    let jsonl = fs::read_to_string(dir.join("run.jsonl")).unwrap();
    for level in ["DEBUG", "INFO", "WARNING", "ERROR"] {
        assert!(human.contains(&format!("UTC] [{level}] [test]")));
        assert!(jsonl.contains(&format!("\"level\":\"{level}\"")));
    }
    for needle in ["secret123", "abc123", "user:pw", "aGVsbG8", "secret456"] {
        assert!(!human.contains(needle));
        assert!(!jsonl.contains(needle));
    }
    let logger = RunLog::new(&root, 256, 2).unwrap();
    for _ in 0..10 {
        logger
            .write(LogLevel::Info, "test", "rotation event", &[])
            .unwrap();
    }
    assert!(dir.join("run.jsonl.2").exists());
    assert!(!dir.join("run.jsonl.3").exists());
}

#[test]
fn recovery_finishes_intent_before_and_after_promotion() {
    for already_promoted in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(tmp.path()).unwrap();
        let current = commit_project(&root, &project()).unwrap();
        let mut next = current.clone();
        next.revision += 1;
        next.status = ProjectStatus::InProgress;
        let current_bytes = fs::read(root.path().join("project.json")).unwrap();
        let next_bytes = serde_json::to_vec(&next).unwrap();
        let intent = serde_json::json!({"previous_sha256": Sha256Digest::from_bytes(&current_bytes), "next_sha256": Sha256Digest::from_bytes(&next_bytes), "next": next});
        fs::write(
            root.path().join("project.intent.json"),
            serde_json::to_vec(&intent).unwrap(),
        )
        .unwrap();
        if already_promoted {
            fs::write(root.path().join("project.json"), &next_bytes).unwrap();
        }
        assert_eq!(load_project(&root).unwrap(), next);
        assert!(!root.path().join("project.intent.json").exists());
    }
}
