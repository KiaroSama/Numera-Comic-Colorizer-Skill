use colorizer_ir::*;
use std::{
    fs,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

struct Interrupted;

fn interrupt_artifact_transaction(
    root: &WorkRoot,
    paths: &[RelativeWorkPath],
    writes: usize,
) -> ColorizerResult<()> {
    let lock = root.lock()?;
    let interrupted = catch_unwind(AssertUnwindSafe(|| {
        with_artifact_transaction(root, &lock, paths, || {
            for path in &paths[..writes] {
                fs::write(root.resolve(path)?, b"uncommitted")?;
            }
            resume_unwind(Box::new(Interrupted));
        })
    }));
    match interrupted {
        Ok(result) => result,
        Err(payload) if payload.is::<Interrupted>() => Ok(()),
        Err(payload) => resume_unwind(payload),
    }
}

#[test]
fn interrupted_artifact_transaction_recovers_every_presence_combination() -> ColorizerResult<()> {
    let paths = [
        "color-bible.json",
        "style-lock.json",
        "scene-context.json",
        "review/ledger.json",
        "rendered/p1.png",
    ]
    .map(|path| RelativeWorkPath::new(path).unwrap());
    let approved = [
        b"{\"a\":1}\n".as_slice(),
        b"{ }\r\n",
        b"{}",
        b"[]\n",
        b"\0\xff",
    ];
    for present in 0..(1 << paths.len()) {
        let tmp = tempfile::tempdir()?;
        let root = WorkRoot::create(tmp.path())?;
        let doc = commit_project(&root, &project())?;
        for (index, (path, bytes)) in paths.iter().zip(approved).enumerate() {
            if present & (1 << index) != 0 {
                fs::write(root.resolve(path)?, bytes)?;
            }
        }
        interrupt_artifact_transaction(&root, &paths, paths.len())?;
        let intent = root.path().join("artifacts.intent.json");
        assert!(intent.is_file());
        for path in &paths {
            assert_eq!(fs::read(root.resolve(path)?)?, b"uncommitted");
        }
        for _ in 0..2 {
            assert_eq!(load_project(&root)?, doc);
            assert!(!intent.exists());
            for (index, (path, bytes)) in paths.iter().zip(approved).enumerate() {
                let live = root.resolve(path)?;
                if present & (1 << index) != 0 {
                    assert_eq!(fs::read(live)?, bytes, "{present:#07b}: {path:?}");
                } else {
                    assert_eq!(
                        fs::read(live).unwrap_err().kind(),
                        std::io::ErrorKind::NotFound,
                        "{present:#07b}: {path:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn corrupt_artifact_backup_refuses_recovery_and_retains_evidence() -> ColorizerResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = WorkRoot::create(tmp.path())?;
    commit_project(&root, &project())?;
    let paths = [
        RelativeWorkPath::new("color-bible.json")?,
        RelativeWorkPath::new("style-lock.json")?,
        RelativeWorkPath::new("scene-context.json")?,
    ];
    fs::write(root.resolve(&paths[0])?, b"approved bible")?;
    fs::write(root.resolve(&paths[1])?, b"approved style")?;
    interrupt_artifact_transaction(&root, &paths, 2)?;

    let intent = root.path().join("artifacts.intent.json");
    let pending = fs::read(&intent)?;
    let manifest: serde_json::Value = serde_json::from_slice(&pending)?;
    let recovery = root.path().join(manifest["directory"].as_str().unwrap());
    let backup = recovery.join("1.bak");
    let mut corrupt = fs::read(&backup)?;
    corrupt[0] ^= 1;
    fs::write(&backup, &corrupt)?;

    assert!(matches!(
        load_project(&root),
        Err(ColorizerError::DigestMismatch(detail)) if detail == "artifact transaction backup"
    ));
    for path in &paths[..2] {
        assert_eq!(fs::read(root.resolve(path)?)?, b"uncommitted");
    }
    assert_eq!(fs::read(intent)?, pending);
    assert!(recovery.is_dir());
    assert_eq!(fs::read(backup)?, corrupt);
    Ok(())
}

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
    assert_eq!(stored.pages[0].original_byte_limit(), 128 << 20);
    fs::File::create(&path)
        .unwrap()
        .set_len(stored.pages[0].original_byte_limit() + 1)
        .unwrap();
    assert!(matches!(
        load_project(&root),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    fs::write(&path, b"original").unwrap();
    assert_eq!(load_project(&root).unwrap(), stored);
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
fn reg_journal_geometry_rejects_changed_source_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = WorkRoot::create(tmp.path()).unwrap();
    let original = RelativeWorkPath::new("originals/book.pdf").unwrap();
    fs::write(root.resolve(&original).unwrap(), b"original").unwrap();
    let mut doc = project();
    doc.source_spec.kind = SourceKind::Pdf;
    doc.source_spec.page_count = 1;
    doc.pages.push(Page {
        page_id: PageId::new("p1").unwrap(),
        source_order: 0,
        display_name: "one.png".into(),
        original_relpath: original,
        original_sha256: Sha256Digest::from_bytes(b"original"),
        canonical_relpath: RelativeWorkPath::new("source/p1.png").unwrap(),
        canonical_sha256: Sha256Digest::from_bytes(b"raster"),
        width: 2,
        height: 2,
        bit_depth: 8,
        has_alpha: false,
        exif_orientation: None,
        icc_policy: "srgb".into(),
        pdf_transform: Some(PdfTransform {
            geometry_version: PDF_GEOMETRY_VERSION,
            dpi: 72.0,
            media_box: [0.0, 0.0, 2.0, 2.0],
            crop_box: None,
            rotation_deg: 0,
            scale_x: 1.0,
            scale_y: 1.0,
        }),
        is_spread: false,
        classification: PageClassification::Monochrome,
        color_pixel_ratio: 0.,
        mask_rev: None,
        layer_rev: None,
        rendered_rev: None,
        review_rev: None,
    });
    let stored = commit_project(&root, &doc).unwrap();
    for modify in [
        |p: &mut Page| p.width = 3,
        |p: &mut Page| p.height = 3,
        |p: &mut Page| p.bit_depth = 16,
        |p: &mut Page| p.has_alpha = true,
        |p: &mut Page| p.exif_orientation = Some(1),
        |p: &mut Page| p.pdf_transform.as_mut().unwrap().rotation_deg = 90,
    ] {
        let mut next = stored.clone();
        modify(&mut next.pages[0]);
        next.validate().unwrap();
        assert!(commit_project(&root, &next).is_err());
        assert_eq!(load_project(&root).unwrap(), stored);
    }
    let manifest = root.path().join("project.json");
    let current = fs::read(&manifest).unwrap();
    let mut invalid = stored.clone();
    invalid.revision += 1;
    invalid.pages[0].has_alpha = true;
    let next_bytes = serde_json::to_vec(&invalid).unwrap();
    let intent = serde_json::json!({"previous_sha256": Sha256Digest::from_bytes(&current), "next_sha256": Sha256Digest::from_bytes(&next_bytes), "next": invalid});
    let path = root.path().join("project.intent.json");
    fs::write(&path, serde_json::to_vec(&intent).unwrap()).unwrap();
    assert!(load_project(&root).is_err());
    assert_eq!(fs::read(&manifest).unwrap(), current);
    fs::remove_file(path).unwrap();
    let mut next = stored.clone();
    next.pages[0].mask_rev = Some(1);
    assert_eq!(
        commit_project(&root, &next).unwrap().pages[0].mask_rev,
        Some(1)
    );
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

#[test]
fn bounded_file_digest_distinguishes_a_directory_from_a_large_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.pdf");
    fs::create_dir(&path).unwrap();
    assert!(matches!(
        Sha256Digest::from_bounded_file(&path, 1),
        Err(ColorizerError::InvalidPath(_))
    ));
    fs::remove_dir(&path).unwrap();
    fs::write(&path, b"AB").unwrap();
    assert!(matches!(
        Sha256Digest::from_bounded_file(&path, 1),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    assert_eq!(
        Sha256Digest::from_bounded_file(&path, 2).unwrap(),
        Sha256Digest::from_bytes(b"AB")
    );
}

#[test]
fn bounded_file_digest_rejects_excess_bytes_instead_of_hashing_a_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("candidate.png");
    fs::write(&path, b"pixel").unwrap();
    let expected = Sha256Digest::from_bytes(b"pixel");
    assert_eq!(Sha256Digest::from_bounded_file(&path, 5).unwrap(), expected);
    fs::write(&path, b"pixels").unwrap();
    assert!(matches!(
        Sha256Digest::from_bounded_file(&path, 5),
        Err(ColorizerError::BudgetExhausted(_))
    ));
    fs::write(&path, b"pixel").unwrap();
    assert_eq!(Sha256Digest::from_bounded_file(&path, 5).unwrap(), expected);
}
