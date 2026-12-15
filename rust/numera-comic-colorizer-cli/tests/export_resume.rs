#[path = "support/flow.rs"]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{ColorBible, ReviewEntry, ReviewLedger, ReviewMode, Sha256Digest, WorkRoot};
use colorizer_review::{PublicationApproval, ReviewPack, ReviewPass, review_entry};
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

#[test]
fn palette_revisions_preserve_unrelated_acceptance_and_resume_without_rerender() {
    let f = Flow::new(2);
    let p = f.project_arg();
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    f.review();
    let original = f.project();
    let affected = original.pages[0].page_id.as_str();
    let unaffected = original.pages[1].page_id.as_str();
    let unrelated_output = f.work.join(format!("rendered/{unaffected}.png"));
    let unrelated_bytes = fs::read(&unrelated_output).unwrap();
    let unrelated_before = original.pages[1].clone();
    let stored: ReviewLedger = read(f.work.join("review/ledger.json"));
    let unrelated_entry = stored
        .entries
        .iter()
        .find(|e| e.page_id.as_str() == unaffected)
        .unwrap()
        .clone();
    let revived = f.ok([
        "palette",
        "revise",
        "--project",
        p,
        "--character",
        "character-1",
        "--state",
        "default",
        "--swatch",
        "cloth.base=FDFFFF",
    ]);
    assert!(revived["affected"].get(affected).is_some());
    assert!(revived["affected"].get(unaffected).is_none());
    let revised = f.project();
    assert_eq!(revised.pages[0].rendered_rev, None);
    assert_eq!(revised.pages[0].review_rev, None);
    assert_eq!(revised.pages[1], unrelated_before);
    assert_eq!(
        f.ok(["qa", "check", "--project", p, "--page", unaffected])[0]["passed"],
        true
    );
    let mut palette: ColorBible = read(f.work.join("color-bible.json"));
    palette.revision += 1;
    let swatch = palette.characters[0]
        .swatches
        .get_mut("cloth.base")
        .unwrap();
    swatch.srgb = [254, 255, 255];
    swatch.linear_rgb = swatch.srgb.map(colorcore_rs::srgb_u8_to_linear);
    swatch.oklab = colorcore_rs::linear_srgb_to_oklab(swatch.linear_rgb);
    swatch.version += 1;
    palette.content_sha256 = colorizer_ir::Sha256Digest::from_bytes(
        &serde_json::to_vec(&(palette.revision, &palette.characters)).unwrap(),
    );
    let rev = palette.revision.to_string();
    write(
        f.work.join(format!("references/palette-{rev}.json")),
        &palette,
    );
    let recolored = f.ok([
        "recolor",
        "--project",
        p,
        "--character",
        "character-1",
        "--state",
        "default",
        "--palette",
        &rev,
    ]);
    assert!(recolored["affected"].get(affected).is_some());
    assert!(recolored["affected"].get(unaffected).is_none());
    f.resolve_masks(affected, "character-1");
    let composed = f.compose();
    assert_eq!(composed.as_array().unwrap().len(), 1);
    assert_eq!(composed[0]["page_id"], affected);
    assert_eq!(fs::read(&unrelated_output).unwrap(), unrelated_bytes);
    let first_pack: Vec<ReviewPack> =
        serde_json::from_value(f.ok(["qa", "review-pack", "--project", p, "--page", affected]))
            .unwrap();
    let root = WorkRoot::open(f.temp.path().join(p)).unwrap();
    let current = f.project();
    let mut entries: Vec<ReviewEntry> = stored
        .entries
        .into_iter()
        .filter(|e| e.page_id.as_str() != affected)
        .collect();
    assert!(entries.contains(&unrelated_entry));
    for item in &first_pack[0].items {
        entries.push(
            review_entry(
                &current,
                &root,
                &current.pages[0].page_id,
                &ReviewPass {
                    run_id: "fixture-review",
                    item_id: &item.item_id,
                    mode: ReviewMode::IndependentAgent,
                    worker_id: Some("fixture-reviewer"),
                },
            )
            .unwrap(),
        );
    }
    write(
        f.temp.path().join("fresh-ledger.json"),
        &ReviewLedger {
            schema_version: 1,
            run_id: "fixture-review".into(),
            entries,
        },
    );
    f.ok([
        "qa",
        "verify-review",
        "--project",
        p,
        "--ledger",
        "fresh-ledger.json",
    ]);
    assert_eq!(
        f.ok(["export", "--project", p, "--out", "updated.cbz"])["page_count"],
        3
    );
    let plan = f.ok(["batch", "plan", "--project", p, "--shards", "2"]);
    assert_eq!(plan["plan"]["shards"].as_array().unwrap().len(), 2);
    assert_eq!(plan, f.ok(["batch", "status", "--project", p]));
    let status = f.ok(["status", "--project", p]);
    assert_eq!(status, f.ok(["resume", "--project", p]));
    let accepted = status["recovery"]["accepted_pages"].as_array().unwrap();
    assert!(accepted.contains(&Value::String(unaffected.into())));
    assert!(accepted.contains(&Value::String(affected.into())));
    assert!(f.compose().as_array().unwrap().is_empty());
    assert_eq!(fs::read(&unrelated_output).unwrap(), unrelated_bytes);
}

#[test]
fn reviewed_colored_pages_are_accepted_without_creating_a_render_or_host_job() {
    for monochrome_pages in [0, 1] {
        let f = Flow::new(monochrome_pages);
        let p = f.project_arg();
        let before = f.project();
        let colored = before.pages.last().unwrap();
        assert_eq!(
            colored.classification,
            colorizer_ir::PageClassification::Colored
        );
        let original = fs::read(f.work.join(colored.original_relpath.as_str())).unwrap();
        let source = fs::read(f.work.join(colored.canonical_relpath.as_str())).unwrap();
        let inspect = || f.ok(["status", "--project", p]);
        let unreviewed = inspect();
        assert!(
            unreviewed["recovery"]["accepted_pages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            unreviewed["recovery"]["unaccepted_pages"]
                .as_array()
                .unwrap()
                .len(),
            before.pages.len()
        );
        if monochrome_pages != 0 {
            f.lock_palette(monochrome_pages);
            f.build_masks(monochrome_pages);
            f.compose();
        }
        f.review();
        f.ok(["export", "--project", p, "--out", "reviewed.cbz"]);
        let status = inspect();
        assert_eq!(status, f.ok(["resume", "--project", p]));
        assert_eq!(
            status["recovery"]["accepted_pages"]
                .as_array()
                .unwrap()
                .len(),
            before.pages.len(),
            "a reviewed, exportable colored page must not leave the coordinator waiting"
        );
        for list in ["unaccepted_pages", "ready_job_ids", "reconcile_attempts"] {
            assert!(
                status["recovery"][list].as_array().unwrap().is_empty(),
                "{list}"
            );
        }
        let after = f.project();
        let reviewed = after.pages.last().unwrap();
        assert_eq!(reviewed.review_rev, Some(0));
        assert!(reviewed.has_current_review());
        assert_eq!(reviewed.rendered_rev, None);
        assert_eq!(reviewed.layer_rev, None);
        let mut pending = reviewed.clone();
        for classification in [
            colorizer_ir::PageClassification::Monochrome,
            colorizer_ir::PageClassification::SpotColor,
            colorizer_ir::PageClassification::Mixed,
        ] {
            pending.classification = classification;
            assert!(!pending.has_current_review());
        }
        pending = reviewed.clone();
        pending.layer_rev = Some(1);
        assert!(!pending.has_current_review());
        pending.rendered_rev = Some(1);
        assert!(!pending.has_current_review());
        assert!(
            !f.work
                .join(format!("rendered/{}.png", colored.page_id))
                .exists()
        );
        assert_eq!(
            fs::read(f.work.join(colored.original_relpath.as_str())).unwrap(),
            original
        );
        assert_eq!(
            fs::read(f.work.join(colored.canonical_relpath.as_str())).unwrap(),
            source
        );

        // The persisted progress marker never replaces the publication evidence.
        let ledger = f.work.join("review/ledger.json");
        let approved = fs::read(&ledger).unwrap();
        let mut stale: Value = serde_json::from_slice(&approved).unwrap();
        let entry = stale["entries"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["page_id"] == colored.page_id.as_str())
            .unwrap();
        entry["review_pack_sha256"] =
            serde_json::to_value(Sha256Digest::from_bytes(b"outdated review")).unwrap();
        let check_block = |remaining| {
            let progress = inspect();
            assert_eq!(progress, f.ok(["resume", "--project", p]));
            let recovery = &progress["recovery"];
            assert_eq!(
                recovery["accepted_pages"].as_array().unwrap().len(),
                remaining
            );
            assert!(
                recovery["unaccepted_pages"]
                    .as_array()
                    .unwrap()
                    .contains(&serde_json::json!(colored.page_id))
            );
            assert!(recovery["blocked_review_reasons"][colored.page_id.as_str()].is_string());
            assert_eq!(recovery["ready_job_ids"], serde_json::json!([]));
            assert_eq!(f.project(), after);
        };
        for replacement in [None, Some(&stale)] {
            if let Some(replacement) = replacement {
                write(&ledger, replacement);
            } else {
                fs::remove_file(&ledger).unwrap();
            }
            check_block(if replacement.is_some() {
                monochrome_pages
            } else {
                0
            });
            let rejected = run(
                f.temp.path(),
                ["export", "--project", p, "--out", "blocked.cbz"],
            );
            assert!(!rejected.status.success());
            assert!(!f.temp.path().join("blocked.cbz").exists());
            assert_eq!(f.project(), after);
        }
        fs::write(&ledger, approved).unwrap();
        let canonical = f.work.join(colored.canonical_relpath.as_str());
        fs::write(&canonical, b"altered canonical").unwrap();
        check_block(monochrome_pages);
        fs::write(canonical, &source).unwrap();
        assert_eq!(inspect(), status);

        f.ok([
            "repair",
            "reopen",
            "--project",
            p,
            "--page",
            colored.page_id.as_str(),
        ]);
        assert!(!f.project().pages.last().unwrap().has_current_review());
        assert_eq!(
            inspect()["recovery"]["unaccepted_pages"],
            serde_json::json!([colored.page_id])
        );
        f.ok(["qa", "verify-review", "--project", p]);
        assert!(
            inspect()["recovery"]["unaccepted_pages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn reviewed_transparent_colored_source_is_accepted_without_altering_samples() {
    let (temp, input) = support::chapter().unwrap();
    let source = input.join("colored-16.png");
    image::ImageBuffer::from_fn(12, 8, |x, y| {
        image::Rgba([
            52_311u16,
            12_345,
            31_234,
            [0, 16_000, 32_000, 65_535][((x + y) % 4) as usize],
        ])
    })
    .save(&source)
    .unwrap();
    let original = fs::read(&source).unwrap();
    support::ok(
        temp.path(),
        ["import", input.to_str().unwrap(), "--out", "Story 色"],
    );
    let f = Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    f.review();
    let page = f.project().pages.remove(0);
    assert_eq!(page.bit_depth, 16);
    assert!(page.has_alpha && page.has_current_review());
    assert_eq!(page.rendered_rev, None);
    let status = f.ok(["resume", "--project", f.project_arg()]);
    assert_eq!(
        status["recovery"]["accepted_pages"],
        serde_json::json!([page.page_id])
    );
    assert!(
        status["recovery"]["unaccepted_pages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let result = f.ok(["export", "--project", f.project_arg(), "--out", "pages"]);
    assert_eq!(result["lossless_verified"], true);
    assert_eq!(
        fs::read(f.temp.path().join("pages/page-00001.png")).unwrap(),
        original
    );
    assert_eq!(
        fs::read(f.work.join(page.original_relpath.as_str())).unwrap(),
        original
    );
}
