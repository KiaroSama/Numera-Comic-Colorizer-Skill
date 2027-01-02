#[path = "support/flow.rs"]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{ColorBible, ReviewEntry, ReviewLedger, ReviewMode, Sha256Digest, WorkRoot};
use colorizer_review::{ReviewPack, ReviewPass, review_entry};
use flow::{Flow, write};
use serde_json::Value;
use support::{read, run};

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
