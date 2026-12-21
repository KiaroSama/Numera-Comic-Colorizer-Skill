#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_ir::{MaskSet, QaReport};
use flow::{Flow, write};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use support::{read, run};

fn snapshot(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(directory, directory, &mut files);
    files
}

#[test]
fn reg_palette_scope_preserves_anonymous_approval() {
    use colorizer_ir::{ColorBible, Sha256Digest};
    use colorizer_review::RegionEvidence;
    for historical in [false, true] {
        let f = Flow::new(2);
        let project = f.project_arg();
        f.lock_palette(2);
        f.build_masks(2);
        let page_id = f.project().pages[1].page_id.clone();
        let masks: MaskSet = read(f.work.join(format!("masks/{page_id}.json")));
        let evidence = f.work.join(format!("masks/{page_id}.regions.json"));
        let mut rows: RegionEvidence = read(&evidence);
        for row in &mut rows.regions {
            row.character_id = None;
            row.state_id = None;
            row.swatch_key = None;
        }
        let plane = |path: &colorizer_ir::RelativeWorkPath| {
            image::open(f.work.join(path.as_str()))
                .unwrap()
                .into_luma8()
                .into_raw()
        };
        write(
            f.temp.path().join("manual.json"),
            &json!({
                "width":masks.width,"height":masks.height,"p":plane(&masks.p_relpath),
                "e":plane(&masks.e_relpath),"u":plane(&masks.u_relpath),"a":plane(&masks.a_relpath),
                "regions":rows.regions
            }),
        );
        f.ok([
            "masks",
            "revise",
            "--project",
            project,
            "--page",
            page_id.as_str(),
            "--override",
            "manual.json",
        ]);
        f.compose();
        if historical {
            let file = f.work.join(format!("rendered/{page_id}.evidence.json"));
            let mut author: Value = read(&file);
            let palette: ColorBible = read(f.work.join("color-bible.json"));
            author["palette_sha256"] = json!(Sha256Digest::from_bytes(
                &serde_json::to_vec(&(palette.locked, &palette.characters)).unwrap()
            ));
            write(file, &author);
        }
        f.review();
        let output = f.work.join(format!("rendered/{page_id}.png"));
        let pack = f.work.join(format!("review/{page_id}/pack.json"));
        let before = [fs::read(&output).unwrap(), fs::read(&pack).unwrap()];
        f.ok([
            "palette",
            "revise",
            "--project",
            project,
            "--character",
            "character-1",
            "--state",
            "default",
            "--swatch",
            "cloth.base=FCFEFD",
        ]);
        let resumed = f.ok(["resume", "--project", project]);
        assert!(
            resumed["recovery"]["accepted_pages"]
                .as_array()
                .unwrap()
                .contains(&json!(page_id)),
            "{resumed}"
        );
        assert_eq!(fs::read(&output).unwrap(), before[0]);
        assert_eq!(fs::read(&pack).unwrap(), before[1]);
        // Only the named page needs its stale swatch rebound to the revised palette.
        f.resolve_masks(f.project().pages[0].page_id.as_str(), "character-1");
        f.compose();
        f.review();
        f.ok(["export", "--project", project, "--out", "book.cbz"]);
        assert_eq!(fs::read(&output).unwrap(), before[0]);
        let mut changed: Value = read(&evidence);
        changed["regions"][0]["srgb"] = json!([10, 20, 30]);
        write(evidence, &changed);
        assert!(
            !run(
                f.temp.path(),
                ["export", "--project", project, "--out", "blocked.cbz"]
            )
            .status
            .success()
        );
    }
}

#[test]
fn reg_derived_alias() {
    let f = Flow::new(2);
    let page = f.project().pages[0].page_id.clone();
    let overlay = f.work.join(format!("masks/{page}.overlay.png"));
    let sentinel = f.temp.path().join("sentinel");
    fs::write(&sentinel, b"do not overwrite").unwrap();
    fs::hard_link(&sentinel, &overlay).unwrap();
    f.ok([
        "masks",
        "build",
        "--project",
        f.project_arg(),
        "--page",
        page.as_str(),
    ]);
    image::open(&overlay).unwrap();
    assert_eq!(fs::read(&sentinel).unwrap(), b"do not overwrite");

    let crop = f.work.join("references/crop.png");
    fs::hard_link(&sentinel, &crop).unwrap();
    let image = image::DynamicImage::ImageLuma8(image::GrayImage::new(4, 4));
    let digest = colorizer_vision::extract_reference_crop(&image, [0, 0, 2, 2], &crop).unwrap();
    assert_eq!(
        digest,
        colorizer_ir::Sha256Digest::from_bytes(&fs::read(&crop).unwrap())
    );
    assert_eq!(image::open(&crop).unwrap().width(), 2);
    assert_eq!(fs::read(&sentinel).unwrap(), b"do not overwrite");

    fs::remove_file(&overlay).unwrap();
    fs::hard_link(&sentinel, &overlay).unwrap();
    let second = &f.project().pages[1];
    fs::write(
        f.work.join(second.canonical_relpath.as_str()),
        b"invalid source",
    )
    .unwrap();
    let before = snapshot(&f.work.join("masks"));
    let failed = run(
        f.temp.path(),
        ["masks", "build", "--project", f.project_arg()],
    );
    assert!(!failed.status.success());
    assert_eq!(snapshot(&f.work.join("masks")), before);
    assert_eq!(fs::read(&sentinel).unwrap(), b"do not overwrite");
}

#[test]
fn rejected_mask_evidence_does_not_poison_a_corrected_retry() {
    let f = Flow::new(1);
    let page = f.project().pages[0].page_id.clone();
    let built = f.ok([
        "masks",
        "build",
        "--project",
        f.project_arg(),
        "--page",
        page.as_str(),
    ]);
    let masks: MaskSet = serde_json::from_value(built[0]["masks"].clone()).unwrap();
    let plane = |path: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(path.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let regions = built[0]["regions"]["regions"].as_array().unwrap().clone();
    assert!(!regions.is_empty());
    let mut bad_regions = regions.clone();
    let mut unknown = regions[0].clone();
    unknown["label"] = json!(60_000);
    bad_regions.push(unknown);
    let mut correction = json!({
        "width": masks.width, "height": masks.height,
        "p": plane(&masks.p_relpath), "e": plane(&masks.e_relpath),
        "u": plane(&masks.u_relpath), "a": plane(&masks.a_relpath),
        "regions": bad_regions, "reason": "Initial correction with invalid evidence"
    });
    let override_path = f.temp.path().join("correction.json");
    write(&override_path, &correction);

    // Rollback restores the uncommitted namespace; unrelated files survive success too.
    fs::write(f.work.join("masks/user-notes.txt"), b"Keep this user note").unwrap();
    let unrelated = format!(
        "{page}-{}-not-a-generated-hash.meta.json",
        masks.revision + 1
    );
    fs::write(
        f.work.join("masks").join(&unrelated),
        b"Keep this unrelated file",
    )
    .unwrap();
    fs::write(
        f.work.join(format!(
            "masks/{page}-{}-{}.meta.json",
            masks.revision + 1,
            "0".repeat(64)
        )),
        b"Keep this preexisting file",
    )
    .unwrap();
    let before = snapshot(&f.work.join("masks"));
    let project_before = fs::read(f.work.join("project.json")).unwrap();
    let failed = run(
        f.temp.path(),
        [
            "masks",
            "revise",
            "--project",
            f.project_arg(),
            "--page",
            page.as_str(),
            "--override",
            "correction.json",
        ],
    );
    assert!(!failed.status.success());
    let error: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(error["code"], "VALIDATION", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("unknown region evidence label"),
        "{error}"
    );
    assert_eq!(
        fs::read(f.work.join("project.json")).unwrap(),
        project_before
    );
    let after_failure = snapshot(&f.work.join("masks"));

    correction["regions"] = json!(regions);
    correction["reason"] = json!("Corrected evidence and revised explanation");
    write(&override_path, &correction);
    let retried = f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page.as_str(),
        "--override",
        "correction.json",
    ]);
    assert_eq!(retried[0]["masks"]["revision"], masks.revision + 1);
    assert_eq!(
        after_failure, before,
        "Rejected mask output was left behind or an existing file was removed"
    );
    let metadata: Value = read(f.work.join(format!(
        "masks/{page}-{}-{}.meta.json",
        masks.revision + 1,
        retried[0]["masks"]["mask_sha256"].as_str().unwrap(),
    )));
    assert_eq!(metadata["reason"], correction["reason"]);
    let committed_prefix = format!("{page}-{}-", masks.revision);
    for (path, bytes) in &before {
        let name = path.to_str().unwrap();
        if name.starts_with(&committed_prefix) || name == "user-notes.txt" || name == unrelated {
            assert_eq!(
                &fs::read(f.work.join("masks").join(path)).unwrap(),
                bytes,
                "Committed or unrelated file {} changed after the retry",
                path.display()
            );
        }
    }
    f.ok([
        "masks",
        "inspect",
        "--project",
        f.project_arg(),
        "--page",
        page.as_str(),
    ]);
}

#[test]
fn failed_later_page_repair_preserves_all_prior_rounds_and_plan() {
    for preexisting_rounds in [false, true] {
        let f = Flow::new(2);
        let project = f.project();
        let first = &project.pages[0];
        let second = &project.pages[1];
        let review = f.work.join("review");
        for page in [first, second] {
            f.ok([
                "qa",
                "check",
                "--project",
                f.project_arg(),
                "--page",
                page.page_id.as_str(),
            ]);
        }
        let second_report = review.join(format!("{}.qa.json", second.page_id));
        let original = fs::read(&second_report).unwrap();
        let mut invalid: QaReport = read(&second_report);
        invalid.page_id = first.page_id.clone();
        write(&second_report, &invalid);
        if preexisting_rounds {
            write(
                review.join(format!("{}.repair-rounds.json", first.page_id)),
                &json!({"completed": [], "pending": null}),
            );
        }
        write(review.join("repair-plan.json"), &json!([]));
        fs::write(review.join("user-notes.txt"), b"Preserve the review notes").unwrap();
        let before = snapshot(&review);
        let project_before = fs::read(f.work.join("project.json")).unwrap();
        let failed = run(
            f.temp.path(),
            ["qa", "repair", "--project", f.project_arg()],
        );
        assert!(!failed.status.success());
        let error: Value = serde_json::from_slice(&failed.stdout).unwrap();
        assert_eq!(error["code"], "VALIDATION", "{error}");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("QA report does not match its repair page"),
            "{error}"
        );
        let after = snapshot(&review);
        assert_eq!(
            after.keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>(),
            "Failed repair created or removed review files (preexisting rounds: {preexisting_rounds})"
        );
        for (path, bytes) in &before {
            assert_eq!(
                &after[path],
                bytes,
                "{} changed during failed repair",
                path.display()
            );
        }
        assert_eq!(
            fs::read(f.work.join("project.json")).unwrap(),
            project_before
        );

        fs::write(&second_report, original).unwrap();
        let retried = f.ok(["qa", "repair", "--project", f.project_arg()]);
        assert_eq!(retried["plans"].as_array().unwrap().len(), 2);
        for page in [first, second] {
            let rounds: Value = read(review.join(format!("{}.repair-rounds.json", page.page_id)));
            assert_eq!(rounds["completed"], json!([]));
            assert_eq!(rounds["pending"]["regions"], json!([null]));
        }
    }
}
