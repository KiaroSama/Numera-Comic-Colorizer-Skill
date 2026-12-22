#[path = "support/flow.rs"]
mod flow;
mod support;

use flow::{Flow, write};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use support::{read, run};

fn snapshots(paths: &[PathBuf]) -> Vec<Vec<u8>> {
    paths.iter().map(|p| fs::read(p).unwrap()).collect()
}

fn assert_unchanged(paths: &[PathBuf], before: &[Vec<u8>]) {
    for (path, before) in paths.iter().zip(before) {
        assert_eq!(
            fs::read(path).unwrap(),
            *before,
            "{} changed after a failed command",
            path.display()
        );
    }
}

#[test]
fn reg_flat_input() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    let project = f.project();
    let first = &project.pages[0].page_id;
    let second = &project.pages[1].page_id;
    let region_path = f.work.join(format!("masks/{second}.regions.json"));
    let valid: Value = read(&region_path);
    let paths = [
        f.work.join("project.json"),
        f.work.join(format!("layers/{first}.json")),
        f.work.join(format!("rendered/{first}.png")),
        f.work.join(format!("rendered/{first}.evidence.json")),
        f.work.join(format!("rendered/{second}.png")),
        f.work.join("palette-dependencies.json"),
    ];
    let before = snapshots(&paths);
    let args = ["compose", "--project", f.project_arg(), "--device", "cpu"];
    let mut missing = valid.clone();
    missing["regions"].as_array_mut().unwrap().pop();
    let mut extra = valid.clone();
    let mut row = extra["regions"][0].clone();
    row["label"] = json!(60_000);
    extra["regions"].as_array_mut().unwrap().push(row);
    let mut shifted = valid.clone();
    let bounds = shifted["regions"][0]["bounds"].as_array_mut().unwrap();
    if bounds[2].as_u64().unwrap() > 1 {
        bounds[2] = json!(bounds[2].as_u64().unwrap() - 1);
    } else {
        bounds[0] = json!(bounds[0].as_u64().unwrap() + 1);
    }
    for altered in [missing, extra, shifted] {
        write(&region_path, &altered);
        let output = run(f.temp.path(), args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("current label raster"));
        assert_unchanged(&paths, &before);
    }
    let mut optional = valid;
    optional["regions"][0]["resolved"] = json!(false);
    optional["regions"][0]["required"] = json!(false);
    write(&region_path, &optional);
    f.ok(args);
}

#[test]
fn reg_estimate_requires_a_stable_read_only_snapshot() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let args = [
        "estimate",
        "--project",
        f.project_arg(),
        "--budget-mib",
        "8",
    ];
    let storage = ["storage-report", "--project", f.project_arg()];
    let locks = [f.work.join(".import.lock"), f.work.join("project.lock")];
    let files = [
        f.work.join("project.json"),
        f.work.join("logs/run.log"),
        f.work.join("logs/run.jsonl"),
    ];
    let before = snapshots(&files);
    let baseline = f.ok(args);
    let storage_baseline = f.ok(storage);
    assert_eq!(baseline["pages"][0]["cpu"]["fits"], true);
    assert!(storage_baseline["logical_bytes"].as_u64().unwrap() > 0);

    for lock in &locks {
        let contents = fs::read(lock).unwrap();
        let handle = fs::File::options()
            .read(true)
            .write(true)
            .open(lock)
            .unwrap();
        handle.lock().unwrap();
        let blocked = run(f.temp.path(), args);
        let report: Value = serde_json::from_slice(&blocked.stdout).unwrap();
        assert!(!blocked.status.success(), "{report}");
        assert_eq!(report["code"], "LOCK_HELD");
        assert!(
            report["message"]
                .as_str()
                .unwrap()
                .contains(lock.file_name().unwrap().to_str().unwrap())
        );
        drop(handle);
        assert_eq!(f.ok(args), baseline);
        assert_eq!(f.ok(storage), storage_baseline);
        assert_eq!(fs::read(lock).unwrap(), contents);
    }

    for lock in &locks {
        fs::remove_file(lock).unwrap();
    }
    assert_eq!(f.ok(args), baseline);
    let no_locks = f.ok(storage);
    assert_eq!(f.ok(storage), no_locks);
    assert!(locks.iter().all(|lock| !lock.exists()));
    assert_unchanged(&files, &before);
}

#[test]
fn reg_estimate_charges_committed_palette_dependencies() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let project = f.project_arg();
    let estimate = ["estimate", "--project", project, "--budget-mib", "8"];
    let baseline = f.ok(estimate);
    assert_eq!(baseline["pages"][0]["cpu"]["fits"], true);
    let available = (8 << 20) - baseline["shared_metadata_bytes"].as_u64().unwrap();
    // Encoded metadata fits at 16 bytes per input byte. The parsed vector needs another two.
    let dependencies = f.work.join("palette-dependencies.json");
    write(
        &dependencies,
        &json!([{
            "page_id": f.project().pages[0].page_id, "region_id": "1",
            "character_id": "a".repeat((available / 17) as usize), "state_id": "default"
        }]),
    );
    let paths = [dependencies, f.work.join("project.json")];
    let before = snapshots(&paths);
    for output in [
        run(f.temp.path(), estimate),
        run(
            f.temp.path(),
            [
                "compose",
                "--project",
                project,
                "--budget-mib",
                "8",
                "--device",
                "cpu",
            ],
        ),
    ] {
        assert!(!output.status.success());
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["code"], "BUDGET_EXHAUSTED", "{error}");
        assert!(
            error.to_string().contains("palette dependencies"),
            "{error}"
        );
        assert_unchanged(&paths, &before);
    }
}

#[test]
fn reg_metadata_budget_and_compose_estimate() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    let page = &f.project().pages[0];
    let history = f.work.join("masks/unused-history.json");
    fs::File::create(&history)
        .unwrap()
        .set_len(1 << 20)
        .unwrap();
    let active = f.work.join(format!("masks/{}.regions.json", page.page_id));
    let paths = [f.work.join("project.json"), active.clone(), history];
    let before = snapshots(&paths);
    let estimate = f.ok([
        "estimate",
        "--project",
        f.project_arg(),
        "--budget-mib",
        "4",
    ]);
    assert_eq!(estimate["estimate_only"], true);
    assert_eq!(estimate["pages"][0]["cpu"]["fits"], true, "{estimate}");
    assert_eq!(estimate["pages"][0]["gpu"]["fits"], true, "{estimate}");
    assert_unchanged(&paths, &before);
    assert!(
        fs::read_dir(f.work.join("rendered"))
            .unwrap()
            .next()
            .is_none()
    );
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--device",
        "cpu",
        "--budget-mib",
        "4",
    ];
    f.ok(args);
    let project = fs::read(f.work.join("project.json")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&active)
        .unwrap()
        .set_len(1 << 20)
        .unwrap();
    let failure = run(f.temp.path(), args);
    assert!(!failure.status.success());
    let error: Value = serde_json::from_slice(&failure.stdout).unwrap();
    assert_eq!(error["code"], "BUDGET_EXHAUSTED");
    assert_eq!(fs::read(f.work.join("project.json")).unwrap(), project);
}

#[test]
fn composition_admits_encoded_planes_before_decoding_or_publication() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let page = &f.project().pages[0];
    let manifest: colorizer_ir::MaskSet = read(f.work.join(format!("masks/{}.json", page.page_id)));
    let png_path = f.work.join(manifest.p_relpath.as_str());
    let paths = [f.work.join("project.json")];
    let before = snapshots(&paths);
    let oversized_mask = fs::OpenOptions::new().write(true).open(&png_path).unwrap();
    let original_len = oversized_mask.metadata().unwrap().len();
    oversized_mask.set_len(4 << 20).unwrap();
    drop(oversized_mask);

    let output = run(
        f.temp.path(),
        [
            "compose",
            "--project",
            f.project_arg(),
            "--device",
            "cpu",
            "--budget-mib",
            "4",
        ],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "BUDGET_EXHAUSTED", "{error}");
    assert!(
        error["message"].as_str().unwrap().contains("PNG file size"),
        "{error}"
    );
    assert_unchanged(&paths, &before);
    assert!(
        !f.work
            .join(format!("rendered/{}.png", page.page_id))
            .exists()
    );
    fs::OpenOptions::new()
        .write(true)
        .open(png_path)
        .unwrap()
        .set_len(original_len)
        .unwrap();
    let report = f.ok([
        "compose",
        "--project",
        f.project_arg(),
        "--device",
        "cpu",
        "--budget-mib",
        "4",
    ]);
    assert_eq!(report[0]["backend"], "cpu");
}

#[test]
fn failed_later_page_compose_preserves_earlier_accepted_artifacts() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    let project = f.project();
    let first = &project.pages[0].page_id;
    let second = &project.pages[1].page_id;
    let bad_regions = f.work.join(format!("masks/{second}.regions.json"));
    let mut evidence: Value = read(&bad_regions);
    evidence["regions"][0]["resolved"] = json!(false);
    write(&bad_regions, &evidence);
    let paths = [
        f.work.join("project.json"),
        f.work.join(format!("layers/{first}.json")),
        f.work.join(format!("rendered/{first}.png")),
        f.work.join(format!("rendered/{first}.evidence.json")),
        f.work.join("palette-dependencies.json"),
    ];
    let before = snapshots(&paths);
    let output = run(
        f.temp.path(),
        ["compose", "--project", f.project_arg(), "--device", "cpu"],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("required region"),
        "{error}"
    );
    assert_unchanged(&paths, &before);
}

#[test]
fn failed_later_page_mask_build_preserves_earlier_mask_revision() {
    let f = Flow::new(2);
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let project = f.project();
    let first = &project.pages[0].page_id;
    let paths = [
        f.work.join("project.json"),
        f.work.join(format!("masks/{first}.json")),
        f.work.join(format!("masks/{first}.regions.json")),
        f.work.join(format!("regions/{first}.json")),
        f.work.join(format!("masks/{first}.overlay.png")),
    ];
    let before = snapshots(&paths);
    fs::write(
        f.work.join(project.pages[1].canonical_relpath.as_str()),
        b"invalid source",
    )
    .unwrap();
    let output = run(
        f.temp.path(),
        ["masks", "build", "--project", f.project_arg()],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "DIGEST_MISMATCH", "{error}");
    assert_unchanged(&paths, &before);
    f.ok([
        "masks",
        "inspect",
        "--project",
        f.project_arg(),
        "--page",
        first.as_str(),
    ]);
}

#[test]
fn failed_palette_publication_preserves_the_locked_palette() {
    let f = Flow::new(1);
    f.lock_palette(1);
    let paths = [f.work.join("project.json"), f.work.join("color-bible.json")];
    let before = snapshots(&paths);
    fs::remove_file(f.work.join("color-memory.md")).unwrap();
    fs::create_dir(f.work.join("color-memory.md")).unwrap();
    let output = run(
        f.temp.path(),
        [
            "palette",
            "revise",
            "--project",
            f.project_arg(),
            "--character",
            "character-1",
            "--state",
            "default",
            "--swatch",
            "cloth.base=FF00FF",
        ],
    );
    assert!(!output.status.success());
    assert_unchanged(&paths, &before);
    assert!(f.work.join("color-memory.md").is_dir());
}

#[test]
fn failed_review_submission_preserves_the_accepted_ledger() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    let paths = [
        f.work.join("project.json"),
        f.work.join("review/ledger.json"),
    ];
    let before = snapshots(&paths);
    let mut ledger: Value = read(&paths[1]);
    ledger["entries"][0]["rendered_sha256"] =
        json!(colorizer_ir::Sha256Digest::from_bytes(b"different render"));
    write(f.temp.path().join("invalid-ledger.json"), &ledger);
    let output = run(
        f.temp.path(),
        [
            "qa",
            "verify-review",
            "--project",
            f.project_arg(),
            "--ledger",
            "invalid-ledger.json",
        ],
    );
    assert!(!output.status.success());
    assert_unchanged(&paths, &before);
    f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        "still-approved.cbz",
    ]);
}

#[test]
fn reg_review_fail_commits_only_current_complete_rejections() {
    let f = Flow::new(2);
    let p = f.project_arg();
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    f.review();
    f.ok(["export", "--project", p, "--out", "approved.cbz"]);
    let paths = [
        f.work.join("project.json"),
        f.work.join("review/ledger.json"),
    ];
    let before = snapshots(&paths);
    let mut rejected: Value = read(&paths[1]);
    let page = f.project().pages[0].page_id.clone();
    rejected["entries"][0]["verdict"] = json!("fail");
    rejected["entries"][0]["defects"] = json!([{
        "code":"WRONG_CHARACTER_STATE","severity":"hard_fail","page_id":page,
        "message":"Fixture character state was rejected"
    }]);
    let submit = |ledger: &Value| {
        write(f.temp.path().join("rejection.json"), ledger);
        run(
            f.temp.path(),
            [
                "qa",
                "verify-review",
                "--project",
                p,
                "--ledger",
                "rejection.json",
            ],
        )
    };
    for (field, value) in [
        (
            "rendered_sha256",
            json!(colorizer_ir::Sha256Digest::from_bytes(b"wrong")),
        ),
        ("reviewer_role", json!("stage6_final_delivery")),
        ("recorded_utc", json!("2000-01-01T00:00:00Z")),
    ] {
        let mut broken = rejected.clone();
        broken["entries"][0][field] = value;
        assert!(!submit(&broken).status.success());
        assert_unchanged(&paths, &before);
    }
    let mut incomplete = rejected.clone();
    incomplete["entries"].as_array_mut().unwrap().pop();
    assert!(!submit(&incomplete).status.success());
    assert_unchanged(&paths, &before);
    assert!(!submit(&rejected).status.success());
    let stored: colorizer_ir::ReviewLedger = read(&paths[1]);
    assert_eq!(stored, serde_json::from_value(rejected).unwrap());
    let current = f.project();
    assert_eq!(current.pages[0].review_rev, None);
    assert!(current.pages[1].review_rev.is_some());
    let status = f.ok(["status", "--project", p]);
    assert!(
        status["recovery"]["unaccepted_pages"]
            .as_array()
            .unwrap()
            .contains(&json!(page))
    );
    assert!(
        !run(
            f.temp.path(),
            ["export", "--project", p, "--out", "blocked.cbz"]
        )
        .status
        .success()
    );
    assert!(
        !run(
            f.temp.path(),
            ["qa", "package", "--project", p, "--package", "approved.cbz"]
        )
        .status
        .success()
    );
    f.review_current_qa();
    f.ok(["export", "--project", p, "--out", "reapproved.cbz"]);
}

#[test]
fn resume_recovers_interrupted_artifacts_before_reading_the_project_journal() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    let page = f.project().pages[0].page_id.clone();
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let rendered = colorizer_ir::RelativeWorkPath::new(format!("rendered/{page}.png")).unwrap();
    let new = colorizer_ir::RelativeWorkPath::new("layers/interrupted.json").unwrap();
    let paths = [f.work.join("project.json"), f.work.join(rendered.as_str())];
    let before = snapshots(&paths);
    let lock = root.lock().unwrap();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = colorizer_ir::with_artifact_transaction(
            &root,
            &lock,
            &[rendered.clone(), new.clone()],
            || -> colorizer_ir::ColorizerResult<()> {
                fs::write(root.resolve(&rendered)?, b"partial image")?;
                fs::write(root.resolve(&new)?, b"partial layer")?;
                fs::write(
                    f.work.join("project.intent.json"),
                    b"partial project journal",
                )?;
                panic!("simulated process interruption");
            },
        );
    }));
    assert!(interrupted.is_err());
    drop(lock);
    f.ok(["resume", "--project", f.project_arg()]);
    assert_unchanged(&paths, &before);
    assert!(!f.work.join(new.as_str()).exists());
    assert!(!f.work.join("project.intent.json").exists());
    assert!(!f.work.join("artifacts.intent.json").exists());
    assert!(!fs::read_dir(&f.work).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("artifact-transaction-")
    }));
}

#[test]
fn compact_palette_proposal_cannot_replace_a_draft_with_unreadable_pretty_json() {
    const LIMIT: usize = 16 << 20;
    let f = Flow::new(1);
    f.lock_palette(1);
    let draft_path = f.work.join("references/palette-proposal.json");
    let mut draft: colorizer_ir::ColorBible = read(f.work.join("color-bible.json"));
    draft.locked = false;
    draft.characters[0].distinguishing_features = vec![String::new()];
    let padding = LIMIT - serde_json::to_vec_pretty(&draft).unwrap().len();
    draft.characters[0].distinguishing_features[0] = "x".repeat(padding);
    let input = f.temp.path().join("candidate.json");
    let propose = || {
        run(
            f.temp.path(),
            [
                "palette",
                "propose",
                "--project",
                f.project_arg(),
                "--file",
                "candidate.json",
            ],
        )
    };
    write(&input, &draft);
    assert!(
        propose().status.success(),
        "exact-limit draft should be accepted"
    );
    assert_eq!(fs::metadata(&draft_path).unwrap().len(), LIMIT as u64);
    let before = colorizer_ir::Sha256Digest::from_file(&draft_path).unwrap();

    draft.characters[0].distinguishing_features[0].push('x');
    write(&input, &draft);
    assert!(fs::metadata(&input).unwrap().len() < LIMIT as u64);
    let output = propose();
    assert!(
        !output.status.success(),
        "unreadable draft replaced the accepted proposal"
    );
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "BUDGET_EXHAUSTED");
    assert_eq!(
        colorizer_ir::Sha256Digest::from_file(&draft_path).unwrap(),
        before
    );
    assert!(
        run(
            f.temp.path(),
            [
                "palette",
                "revise",
                "--project",
                f.project_arg(),
                "--file",
                draft_path.to_str().unwrap(),
                "--character",
                "character-1",
                "--state",
                "default",
            ],
        )
        .status
        .success()
    );
    assert_eq!(f.project().color_bible_rev, Some(2));
}

#[test]
fn recolor_checks_the_archive_identity_and_approval_before_any_write() {
    use colorizer_ir::{ColorBible, ReviewStatus, Sha256Digest};
    let f = Flow::new(1);
    f.lock_palette(1);
    let paths = [
        "project.json",
        "color-bible.json",
        "references/palette-1.json",
        "references/bank.json",
        "color-memory.md",
    ]
    .map(|name| f.work.join(name));
    let before = snapshots(&paths);
    let mut valid: ColorBible = read(&paths[1]);
    valid.revision = 2;
    valid.characters[0]
        .swatches
        .get_mut("cloth.base")
        .unwrap()
        .version += 1;
    let archive_digest = |b: &ColorBible| {
        Sha256Digest::from_bytes(&serde_json::to_vec(&(b.revision, &b.characters)).unwrap())
    };
    valid.content_sha256 = archive_digest(&valid);
    let command = |revision| {
        [
            "recolor",
            "--project",
            f.project_arg(),
            "--character",
            "character-1",
            "--state",
            "default",
            "--palette",
            revision,
        ]
    };
    for (filename, mutation, expected) in [
        ("99", "none", "VALIDATION"),
        ("2", "digest", "DIGEST_MISMATCH"),
        ("2", "missing-evidence", "MISSING_ARTIFACT"),
        ("2", "provisional", "VALIDATION"),
    ] {
        let mut bad = valid.clone();
        let swatch = bad.characters[0].swatches.get_mut("cloth.base").unwrap();
        match mutation {
            "digest" => bad.content_sha256 = Sha256Digest::from_bytes(b"old digest"),
            "missing-evidence" => {
                swatch.evidence_ids = vec!["missing-reference".into()];
                bad.content_sha256 = archive_digest(&bad);
            }
            "provisional" => {
                swatch.status = ReviewStatus::Provisional;
                bad.content_sha256 = archive_digest(&bad);
            }
            _ => (),
        }
        let file = f.work.join(format!("references/palette-{filename}.json"));
        write(&file, &bad);
        let candidate = fs::read(&file).unwrap();
        let output = run(f.temp.path(), command(filename));
        assert!(
            !output.status.success(),
            "{mutation} in palette-{filename}.json"
        );
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["code"], expected, "{error}");
        assert_unchanged(&paths, &before);
        assert_eq!(fs::read(&file).unwrap(), candidate);
        fs::remove_file(file).unwrap();
        assert!(!f.work.join("references/palette-2.json").exists());
    }
    write(f.work.join("references/palette-2.json"), &valid);
    let bank: colorizer_ir::ReferenceBankFile = read(&paths[3]);
    let reference = f.work.join(bank.records[0].local_relpath.as_str());
    let original = fs::read(&reference).unwrap();
    let archive = f.work.join("references/palette-2.json");
    let archive_bytes = fs::read(&archive).unwrap();
    fs::remove_file(&reference).unwrap();
    for missing in [true, false] {
        if !missing {
            fs::write(&reference, b"changed backing bytes").unwrap();
        }
        let refused = run(f.temp.path(), command("2"));
        assert!(!refused.status.success());
        assert_unchanged(&paths, &before);
        assert_eq!(fs::read(&archive).unwrap(), archive_bytes);
    }
    fs::write(&reference, original).unwrap();
    assert_eq!(f.ok(command("2"))["palette_revision"], 2);
    assert_eq!(read::<ColorBible>(f.work.join("color-bible.json")), valid);
}
