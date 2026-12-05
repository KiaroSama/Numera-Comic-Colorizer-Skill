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
