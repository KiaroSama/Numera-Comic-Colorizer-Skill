#[path = "support/flow.rs"]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{Sha256Digest, WorkRoot};
use colorizer_review::{PublicationApproval, ReviewPack};
use flow::{Flow, write};
use serde_json::Value;
use support::{read, run};

#[test]
fn preview_is_marked_and_only_reviewed_pages_can_be_exported() {
    let cwd = tempfile::tempdir().unwrap();
    let preview_help = run(cwd.path(), ["preview", "--help"]);
    let export_help = run(cwd.path(), ["export", "--help"]);
    assert!(preview_help.status.success() && export_help.status.success());
    let preview_help = String::from_utf8(preview_help.stdout).unwrap();
    let export_help = String::from_utf8(export_help.stdout).unwrap();
    assert!(preview_help.contains("png-dir"));
    for format in ["cbz", "pdf"] {
        assert!(!preview_help.contains(format));
        assert!(export_help.contains(format));
    }
    let f = Flow::new(1);
    let p = f.project_arg();
    f.ok([
        "preview",
        "--project",
        p,
        "--out",
        "Preview output",
        "--format",
        "png-dir",
    ]);
    let warning =
        fs::read_to_string(f.temp.path().join("Preview output/PREVIEW-UNFINISHED.txt")).unwrap();
    assert!(warning.to_ascii_lowercase().contains("unfinished"));
    for (out, fmt) in [("preview.cbz", "cbz"), ("preview.pdf", "pdf")] {
        let refused = run(
            f.temp.path(),
            ["preview", "--project", p, "--out", out, "--format", fmt],
        );
        assert!(!refused.status.success());
        let error: Value = serde_json::from_slice(&refused.stdout).unwrap();
        assert_eq!(error["code"], "UNSUPPORTED_INPUT");
        assert!(!f.temp.path().join(out).exists());
    }
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();

    // An unused host request can wait while the independently composed local page is reviewed.
    let mut observation: Value = serde_json::from_str(include_str!(
        "../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    observation["source_edit"] = serde_json::json!("unknown");
    let capabilities = "waiting-host.json";
    write(f.temp.path().join(capabilities), &observation);
    let waiting = f.ok([
        "jobs",
        "prepare",
        "--project",
        p,
        "--capabilities",
        capabilities,
        "--mode",
        "smooth-field",
    ]);
    let id = waiting[0]["render_job_id"].as_str().unwrap();
    let prompt: Value = read(f.work.join(format!("jobs/{id}.prompt.json")));
    assert_eq!(prompt["route"], "awaiting_host_render");
    let refused = run(
        f.temp.path(),
        [
            "export",
            "--project",
            p,
            "--out",
            "blocked.cbz",
            "--format",
            "cbz",
        ],
    );
    assert!(!refused.status.success());
    let diagnostic: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("publication blocked")
    );
    let forced = run(
        f.temp.path(),
        ["export", "--project", p, "--out", "blocked.cbz", "--force"],
    );
    assert!(!forced.status.success());
    assert!(String::from_utf8_lossy(&forced.stderr).contains("--force"));
    assert!(!f.temp.path().join("blocked.cbz").exists());
    f.review();
    for (target, leaf, format) in [
        ("book.pdf/", "book.pdf", "pdf"),
        ("book.cbz/.", "book.cbz", "cbz"),
    ] {
        let rejected = run(
            f.temp.path(),
            [
                "export",
                "--project",
                p,
                "--out",
                target,
                "--format",
                format,
            ],
        );
        assert!(!rejected.status.success());
        let diagnostic: Value = serde_json::from_slice(&rejected.stdout).unwrap();
        assert!(
            diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("must end in a filename")
        );
        assert!(!f.temp.path().join(leaf).exists());
    }
    for (out, format) in [
        ("Final pngs/", "png-dir"),
        ("final.cbz", "cbz"),
        ("final.pdf", "pdf"),
    ] {
        let report = f.ok(["export", "--project", p, "--out", out, "--format", format]);
        assert_eq!(report["page_count"], 2);
        assert_eq!(
            report,
            f.ok(["qa", "package", "--project", p, "--package", out])
        );
    }
}

#[test]
fn package_qa_rechecks_review_evidence_for_every_delivery_format() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    let outputs = ["pages", "book.cbz", "book.pdf"];
    let verify = |out| ["qa", "package", "--project", p, "--package", out];
    for out in outputs {
        let report = f.ok(["export", "--project", p, "--out", out]);
        assert_eq!(report, f.ok(verify(out)));
    }

    let ledger = f.work.join("review/ledger.json");
    let approved = fs::read(&ledger).unwrap();
    fs::remove_file(&ledger).unwrap();
    for out in outputs {
        let rejected = run(f.temp.path(), verify(out));
        assert!(
            !rejected.status.success(),
            "missing review accepted for {out}"
        );
        let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
        assert!(error["message"].as_str().unwrap().contains("visual review"));
        assert!(!ledger.exists());
    }
    fs::write(&ledger, &approved).unwrap();
    for out in outputs {
        assert_eq!(f.ok(verify(out))["lossless_verified"], true);
    }
}

#[test]
fn an_older_report_cannot_approve_an_identical_recomposition() {
    let f = Flow::new(1);
    let project = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.ok(["qa", "check", "--project", project]);
    let report = f.work.join("review/p00001.qa.json");
    let old: Value = read(&report);
    f.compose();
    f.review();
    let current: Value = read(&report);
    assert_eq!(old["rendered_sha256"], current["rendered_sha256"]);
    assert_ne!(old["rendered_rev"], current["rendered_rev"]);
    f.ok(["export", "--project", project, "--out", "book.cbz"]);
    let verify = [
        "qa",
        "package",
        "--project",
        project,
        "--package",
        "book.cbz",
    ];
    let export = ["export", "--project", project, "--out", "copy.cbz"];
    let ledger = f.work.join("review/ledger.json");
    let approved = fs::read(&ledger).unwrap();
    let mut missing_revision = current.clone();
    missing_revision
        .as_object_mut()
        .unwrap()
        .remove("rendered_rev");
    let mut edited = current.clone();
    edited["passed"] = Value::Bool(false);
    for stale in [old, missing_revision, edited] {
        write(&report, &stale);
        assert!(!run(f.temp.path(), verify).status.success());
        assert!(!run(f.temp.path(), export).status.success());
        assert!(
            !run(f.temp.path(), ["qa", "verify-review", "--project", project])
                .status
                .success()
        );
        assert!(!f.temp.path().join("copy.cbz").exists());
        assert_eq!(fs::read(&ledger).unwrap(), approved);
    }
    write(&report, &current);
    assert_eq!(f.ok(verify)["lossless_verified"], true);
    f.ok(export);
}

#[test]
fn changing_a_passing_policy_requires_review_even_when_images_are_identical() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    f.ok(["export", "--project", p, "--out", "approved.cbz"]);
    let verify = ["qa", "package", "--project", p, "--package", "approved.cbz"];
    let pack = f.work.join("review/p00001/pack.json");
    let old: ReviewPack = read(&pack);
    let mut policy = serde_json::to_value(colorizer_review::QaPolicy::builtin().unwrap()).unwrap();
    policy["thresholds"]["max_novel_chroma_edge_ratio"]["value"] = Value::from(0.009);
    write(f.temp.path().join("policy.json"), &policy);
    let check = ["qa", "check", "--project", p, "--policy", "policy.json"];
    assert_eq!(f.ok(check)[0]["passed"], true);
    assert!(!run(f.temp.path(), verify).status.success());
    f.ok(["qa", "review-pack", "--project", p]);
    let new: ReviewPack = read(pack);
    assert_eq!(old.files, new.files);
    assert_ne!(old.review_pack_sha256, new.review_pack_sha256);
    assert!(!run(f.temp.path(), verify).status.success());
    f.review_current_qa();
    f.ok(check);
    f.ok(verify);
    f.ok(["qa", "check", "--project", p]);
    assert!(!run(f.temp.path(), verify).status.success());
    f.review();
    f.ok(verify);
}

#[test]
fn approval_detects_a_policy_replacement_even_when_the_page_still_passes() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let approval = PublicationApproval::acquire(&root, None).unwrap();
    let path = f.work.join("review/p00001.qa.json");
    let original = fs::read(&path).unwrap();
    let mut changed: Value = serde_json::from_slice(&original).unwrap();
    let mut policy = colorizer_review::QaPolicy::builtin().unwrap();
    policy.calibration_note.push_str(" Updated calibration.");
    changed["repair_policy"] = serde_json::to_value(policy).unwrap();
    write(&path, &changed);
    assert!(approval.check_current().is_err());
    fs::write(&path, original).unwrap();
    approval.check_current().unwrap();
}

#[test]
fn package_qa_rejects_matching_render_and_delivery_after_a_protected_pixel_changes() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    f.ok(["export", "--project", p, "--out", "pages"]);
    let render = f.work.join("rendered/p00001.png");
    let delivery = f.temp.path().join("pages/page-00001.png");
    let before = fs::read(&render).unwrap();
    let mut pixels = image::open(&render).unwrap().into_rgba8();
    assert_eq!(pixels.get_pixel(0, 0).0, [0, 0, 0, 255]);
    pixels.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    pixels.save(&render).unwrap();
    fs::copy(&render, &delivery).unwrap();
    let args = ["qa", "package", "--project", p, "--package", "pages"];
    let rejected = run(f.temp.path(), args);
    assert!(
        !rejected.status.success(),
        "changed ink was verified as lossless"
    );
    assert_eq!(fs::read(&render).unwrap(), fs::read(&delivery).unwrap());
    fs::write(&render, &before).unwrap();
    fs::write(&delivery, &before).unwrap();
    assert_eq!(f.ok(args)["lossless_verified"], true);
}

#[test]
fn export_quality_is_verified_without_changing_reviewed_bytes() {
    let (temp, input) = support::chapter().unwrap();
    let texture = |x: u32, y: u32| ((73 * x + 113 * y + 13 * x * y) % 23) as u8;
    image::RgbImage::from_fn(192, 128, |x, y| {
        let gray = if y == 0 {
            0
        } else {
            190 + (x / 8) as u8 + texture(x, y)
        };
        image::Rgb([gray; 3])
    })
    .save(input.join("page_2.png"))
    .unwrap();
    image::RgbImage::from_fn(192, 128, |x, y| {
        let grain = texture(x, y);
        image::Rgb([
            170 + (x / 4) as u8 + grain,
            55 + (y / 2) as u8 + grain,
            115 + (x / 6) as u8 + grain,
        ])
    })
    .save(input.join("page_10.png"))
    .unwrap();
    support::ok(
        temp.path(),
        ["import", input.to_str().unwrap(), "--out", "Story 色"],
    );
    let f = Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    assert_eq!(f.compose().as_array().unwrap().len(), 1);
    f.review();

    let snapshot = || {
        ["originals", "rendered"]
            .into_iter()
            .flat_map(|directory| {
                fs::read_dir(f.work.join(directory)).unwrap().map(|entry| {
                    let path = entry.unwrap().path();
                    let digest = Sha256Digest::from_file(&path).unwrap();
                    (path, digest)
                })
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = snapshot();
    assert!(
        before
            .keys()
            .any(|file| file.starts_with(f.work.join("originals")))
    );
    assert!(
        before
            .keys()
            .any(|file| file.starts_with(f.work.join("rendered")))
    );
    let check = |out: &str, report: Value, lossless: bool| {
        assert_eq!(report["page_count"], 2);
        assert_eq!(report["lossless_verified"], lossless, "{out}");
        let reopened = f.ok(["qa", "package", "--project", p, "--package", out]);
        assert_eq!(reopened["page_count"], 2);
        assert_eq!(reopened["lossless_verified"], lossless, "reopened {out}");
    };
    check(
        "default.cbz",
        f.ok([
            "export",
            "--project",
            p,
            "--out",
            "default.cbz",
            "--format",
            "cbz",
        ]),
        true,
    );
    for (out, format, quality) in [
        ("very-low.cbz", "cbz", "very-low"),
        ("low.cbz", "cbz", "low"),
        ("medium.cbz", "cbz", "medium"),
        ("high.cbz", "cbz", "high"),
        ("lossless.cbz", "cbz", "lossless"),
        ("medium.pdf", "pdf", "medium"),
        ("compressed pages", "png-dir", "low"),
    ] {
        let report = f.ok([
            "export",
            "--project",
            p,
            "--out",
            out,
            "--format",
            format,
            "--quality",
            quality,
        ]);
        check(out, report, quality == "lossless");
    }
    let size = |out: &str| fs::metadata(f.temp.path().join(out)).unwrap().len();
    let small = size("very-low.cbz");
    for larger in ["high.cbz", "lossless.cbz"] {
        let large = size(larger);
        assert!(
            small < large,
            "very-low ({small} bytes) must be smaller than {larger} ({large} bytes)"
        );
    }
    assert_eq!(snapshot(), before);
    let typo = run(
        f.temp.path(),
        [
            "export",
            "--project",
            p,
            "--out",
            "typo.cbz",
            "--quality",
            "loseless",
        ],
    );
    assert!(!typo.status.success());
    let error = String::from_utf8(typo.stderr).unwrap();
    assert!(
        error.contains("invalid value 'loseless'") && error.contains("--quality"),
        "{error}"
    );
    assert!(!f.temp.path().join("typo.cbz").exists());
}
