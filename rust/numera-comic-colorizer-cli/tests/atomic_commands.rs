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
