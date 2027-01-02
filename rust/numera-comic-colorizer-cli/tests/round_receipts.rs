#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::{
    ColorizerError, ReferenceBankFile, ReferenceSourceType, SCHEMA_VERSION, Sha256Digest,
};
use flow::{Flow, write};
use numera_comic_colorizer_cli::cli::{Cli, Command, References};
use serde_json::{Value, json};
use std::fs;
use support::{read, run};

fn reference_manifest(f: &Flow, id: &str, tone: u8, source_type: ReferenceSourceType) -> String {
    let relative = format!("references/{id}.png");
    let image = f.work.join(&relative);
    image::RgbImage::from_pixel(8, 8, image::Rgb([235, 122, tone]))
        .save(&image)
        .unwrap();
    let manifest = format!("{id}.json");
    write(
        f.temp.path().join(&manifest),
        &json!({"schema_version": SCHEMA_VERSION, "records": [{
            "ref_id": id,
            "local_relpath": relative,
            "sha256": Sha256Digest::from_file(&image).unwrap(),
            "source_type": source_type,
            "priority": source_type.priority(),
            "retrieved_utc": "2026-11-29T00:00:00Z",
            "attribution": "fixture official release",
            "crop_rect": [0, 0, 8, 8],
            "series_edition": "fixture-edition-1",
            "character_id": "character-1",
            "state_id": "default",
            "status": "approved"
        }]}),
    );
    manifest
}

fn search_args<'a>(
    project: &'a str,
    manifest: &'a str,
    target: &'a str,
    id: &'a str,
) -> [&'a str; 10] {
    [
        "references",
        "ingest",
        "--project",
        project,
        "--manifest",
        manifest,
        "--record-search-round",
        target,
        "--search-round-id",
        id,
    ]
}

#[test]
fn reg_draft_discovery_completed_search_submissions_survive_replay_and_planning() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    assert_eq!(
        f.ok(["references", "discover", "--project", p])["search_briefs"],
        json!([])
    );
    let palette = f.work.join("color-bible.json");
    let mut unresolved: Value = read(&palette);
    unresolved["characters"][0]["swatches"]["cloth.base"]["status"] = json!("provisional");
    write(f.temp.path().join("draft.json"), &unresolved);
    f.ok(["palette", "propose", "--project", p, "--file", "draft.json"]);
    let plan = || f.ok(["references", "discover", "--project", p]);
    let path = f.work.join("references/search-rounds.json");
    assert_eq!(plan()["search_briefs"][0]["round"], 1);
    assert_eq!(plan()["search_briefs"][0]["round"], 1);
    assert!(!path.exists());

    let batch_a = reference_manifest(&f, "official-a", 42, ReferenceSourceType::OfficialMaterial);
    let batch_b = reference_manifest(&f, "official-b", 43, ReferenceSourceType::OfficialMaterial);
    let submit = |manifest: &str, id: &str| f.ok(search_args(p, manifest, "character-1", id));
    assert_eq!(
        submit(&batch_a, "completed-1")["added"][0]["ref_id"],
        "official-a"
    );
    let first = fs::read(&path).unwrap();
    let receipts: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(receipts.as_array().unwrap().len(), 1);
    assert_eq!(receipts[0]["state_id"], "default");
    assert_eq!(plan()["search_briefs"][0]["round"], 2);
    assert_eq!(submit(&batch_a, "completed-1")["added"], json!([]));
    assert_eq!(
        submit(&batch_b, "completed-1")["added"][0]["ref_id"],
        "official-b"
    );
    assert_eq!(fs::read(&path).unwrap(), first);
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    assert_eq!(bank.records.len(), 3);
    for id in ["official-a", "official-b"] {
        assert!(bank.records.iter().any(|record| record.ref_id == id));
    }

    write(
        f.temp.path().join("empty.json"),
        &json!({"schema_version": SCHEMA_VERSION, "records": []}),
    );
    f.ok([
        "references",
        "ingest",
        "--project",
        p,
        "--manifest",
        "empty.json",
    ]);
    assert_eq!(fs::read(&path).unwrap(), first);
    submit("empty.json", "completed-2");
    assert_eq!(plan()["search_briefs"][0]["round"], 3);
    let second = fs::read(&path).unwrap();
    submit("empty.json", "completed-2");
    assert_eq!(fs::read(&path).unwrap(), second);
    submit("empty.json", "completed-3");
    assert_eq!(plan()["search_briefs"], json!([]));
    let draft = f.work.join("references/palette-proposal.json");
    let mut corrupt: Value = read(&draft);
    corrupt["revision"] = json!(99);
    write(&draft, &corrupt);
    assert!(
        !run(f.temp.path(), ["references", "discover", "--project", p])
            .status
            .success()
    );
    fs::remove_file(draft).unwrap();
    assert_eq!(plan()["search_briefs"], json!([]));
}

#[test]
fn local_cover_crops_spend_no_search_rounds() {
    let f = Flow::new(1);
    for tone in 1..=4 {
        let id = format!("cover-{tone}");
        let manifest = reference_manifest(&f, &id, tone, ReferenceSourceType::LocalColoredPage);
        let result = f.ok([
            "references",
            "ingest",
            "--project",
            f.project_arg(),
            "--manifest",
            &manifest,
        ]);
        assert_eq!(result["added"][0]["ref_id"], id);
    }
    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    assert_eq!(bank.records.len(), 4);
    assert!(!f.work.join("references/search-rounds.json").exists());
}

#[test]
fn exhausted_search_budget_only_blocks_new_rounds_for_the_same_target() {
    let f = Flow::new(1);
    let p = f.project_arg();
    let target = "character-1:default";
    let first = reference_manifest(&f, "official-a", 42, ReferenceSourceType::OfficialMaterial);
    let next = reference_manifest(&f, "official-b", 43, ReferenceSourceType::OfficialMaterial);
    for id in ["r1", "r2", "r3"] {
        f.ok(search_args(p, &first, target, id));
    }
    let bank_path = f.work.join("references/bank.json");
    let project_path = f.work.join("project.json");
    let round_path = f.work.join("references/search-rounds.json");
    let bank_before = fs::read(&bank_path).unwrap();
    let project_before = fs::read(&project_path).unwrap();
    let rounds_before = fs::read(&round_path).unwrap();
    let receipts: Value = serde_json::from_slice(&rounds_before).unwrap();
    assert_eq!(receipts.as_array().unwrap().len(), 3);
    let rejected = run(f.temp.path(), search_args(p, &next, target, "r4"));
    assert!(!rejected.status.success());
    let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(error["code"], "BUDGET_EXHAUSTED");
    assert_eq!(fs::read(&bank_path).unwrap(), bank_before);
    assert_eq!(fs::read(&project_path).unwrap(), project_before);
    assert_eq!(fs::read(&round_path).unwrap(), rounds_before);

    let locked = reference_manifest(&f, "locked", 44, ReferenceSourceType::UserLocked);
    let result = f.ok([
        "references",
        "ingest",
        "--project",
        p,
        "--manifest",
        &locked,
    ]);
    assert_eq!(result["added"][0]["ref_id"], "locked");
    assert_eq!(
        f.ok(search_args(p, &next, target, "r1"))["added"][0]["ref_id"],
        "official-b"
    );
    assert_eq!(fs::read(&round_path).unwrap(), rounds_before);

    for (other_target, id) in [
        ("character-1:alternate", "r4"),
        ("character-2:default", "r5"),
    ] {
        let rejected = run(f.temp.path(), search_args(p, &first, other_target, "r1"));
        assert!(!rejected.status.success());
        let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
        assert_eq!(error["code"], "CONFLICT");
        f.ok(search_args(p, &first, other_target, id));
    }
    let receipts: Value = read(round_path);
    assert_eq!(receipts.as_array().unwrap().len(), 5);
}

#[test]
fn search_round_id_requires_an_explicit_target() {
    let f = Flow::new(1);
    let manifest = reference_manifest(&f, "cover", 42, ReferenceSourceType::LocalColoredPage);
    let rejected = run(
        f.temp.path(),
        [
            "references",
            "ingest",
            "--project",
            f.project_arg(),
            "--manifest",
            &manifest,
            "--search-round-id",
            "r1",
        ],
    );
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("--record-search-round"));

    let error = numera_comic_colorizer_cli::run(Cli {
        json: true,
        command: Command::References {
            action: References::Ingest {
                project: f.work.clone(),
                manifest: f.temp.path().join(manifest),
                record_search_round: None,
                search_round_id: Some("r1".into()),
            },
        },
    })
    .unwrap_err();
    assert!(matches!(error, ColorizerError::Validation(message)
        if message == "--search-round-id requires --record-search-round"));
    assert!(!f.work.join("references/bank.json").exists());
    assert!(!f.work.join("references/search-rounds.json").exists());
}

#[test]
fn only_rechecked_repair_revisions_spend_the_persisted_budget() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    let page = f.project().pages[0].page_id.clone();
    let rendered = f.work.join(format!("rendered/{page}.png"));
    let path = f.work.join(format!("review/{page}.repair-rounds.json"));
    let check = || f.ok(["qa", "check", "--project", p, "--page", page.as_str()]);
    let plan = || f.ok(["repair", "plan", "--project", p]);

    for round in 1..=3 {
        fs::write(&rendered, b"broken rendered page").unwrap();
        assert_eq!(check()[0]["passed"], false);
        assert_eq!(plan()["plans"][0]["items"][0]["round"], round);
        assert_eq!(plan()["plans"][0]["items"][0]["round"], round);
        let baseline = fs::read(&path).unwrap();
        check();
        assert_eq!(fs::read(&path).unwrap(), baseline);
        f.compose();
        assert_eq!(check()[0]["passed"], true);
        let receipts: Value = read(&path);
        assert_eq!(
            receipts["completed"].as_array().unwrap().len(),
            round as usize
        );
        let completed = fs::read(&path).unwrap();
        check();
        assert_eq!(fs::read(&path).unwrap(), completed);
    }
    fs::write(&rendered, b"broken rendered page").unwrap();
    let failed = check();
    assert_eq!(failed[0]["passed"], false);
    let strict = run(
        f.temp.path(),
        [
            "qa",
            "check",
            "--fail-on-defects",
            "--project",
            p,
            "--page",
            page.as_str(),
        ],
    );
    assert_eq!(strict.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&strict.stdout).unwrap();
    assert_eq!(
        report[0]["hard_gate_failures"],
        failed[0]["hard_gate_failures"]
    );
    let chapter = run(
        f.temp.path(),
        ["qa", "check", "--fail-on-defects", "--project", p],
    );
    assert_eq!(chapter.status.code(), Some(1));
    let rows: Vec<Value> = serde_json::from_slice(&chapter.stdout).unwrap();
    assert!(rows.iter().any(|row| row["passed"] == true));
    assert!(
        rows.iter()
            .any(|row| row["page_id"] == page.as_str() && row["passed"] == false)
    );
    assert_eq!(plan()["blocked"], true);
    assert_eq!(plan()["plans"][0]["items"][0]["round"], 3);
    f.compose();
    f.review();
    let receipts: Value = read(path);
    assert_eq!(receipts["completed"].as_array().unwrap().len(), 3);
}

// A correctly quantized flat render now has zero residual. Model one real, sub-threshold
// color error and bind the fixture's evidence to those exact bytes for strict-policy tests.
fn compose_with_small_drift(f: &Flow) {
    f.compose();
    for page in f
        .project()
        .pages
        .iter()
        .filter(|p| p.rendered_rev.is_some())
    {
        let id = &page.page_id;
        let masks: colorizer_ir::MaskSet = read(f.work.join(format!("masks/{id}.json")));
        let alpha = image::open(f.work.join(masks.a_relpath.as_str()))
            .unwrap()
            .into_luma8();
        let (x, y, _) = alpha
            .enumerate_pixels()
            .find(|(_, _, a)| a[0] == 255)
            .unwrap();
        let png = f.work.join(format!("rendered/{id}.png"));
        let mut image = image::open(&png).unwrap();
        let pixel = match &mut image {
            image::DynamicImage::ImageRgb8(rgb) => &mut rgb.get_pixel_mut(x, y)[0],
            image::DynamicImage::ImageRgba8(rgba) => &mut rgba.get_pixel_mut(x, y)[0],
            _ => panic!("expected an 8-bit render"),
        };
        *pixel = pixel.checked_sub(1).unwrap();
        image.save(&png).unwrap();
        let proof = f.work.join(format!("rendered/{id}.evidence.json"));
        let mut record: Value = read(&proof);
        record["rendered_sha256"] = json!(Sha256Digest::from_file(&png).unwrap());
        write(proof, &record);
    }
}

#[test]
fn repair_requires_current_qa_and_keeps_custom_policy_across_rechecks() {
    let f = Flow::new(1);
    let project = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    compose_with_small_drift(&f);
    let page = f.project().pages[0].page_id.clone();
    let review = f.work.join("review");
    let report_path = review.join(format!("{page}.qa.json"));
    let plan_path = review.join("repair-plan.json");
    let rendered = f.work.join(format!("rendered/{page}.png"));
    let mut policy: Value =
        serde_json::from_str(include_str!("../../../config/qa-policy.json")).unwrap();
    policy["thresholds"]["max_palette_oklab_distance"]["value"] = json!(0.0);
    write(f.temp.path().join("strict.json"), &policy);
    let check = || {
        f.ok([
            "qa",
            "check",
            "--project",
            project,
            "--page",
            page.as_str(),
            "--policy",
            "strict.json",
        ])
    };
    check();
    let explicit_report = fs::read(&report_path).unwrap();
    f.ok([
        "qa",
        "review-pack",
        "--project",
        project,
        "--page",
        page.as_str(),
    ]);
    assert_eq!(fs::read(&report_path).unwrap(), explicit_report);
    let stored: Value = read(&report_path);
    let saved_policy: colorizer_review::QaPolicy =
        serde_json::from_value(stored["repair_policy"].clone()).unwrap();
    assert_eq!(saved_policy, serde_json::from_value(policy).unwrap());
    f.ok(["repair", "plan", "--project", project]);
    let before = fs::read(&plan_path).unwrap();
    let rounds = review.join(format!("{page}.repair-rounds.json"));
    let prior_rounds = fs::read(&rounds).ok();
    let before_project = fs::read(f.work.join("project.json")).unwrap();
    fs::write(&rendered, b"unfinished render").unwrap();
    for (group, subcommand) in [("repair", "plan"), ("qa", "repair")] {
        let result = run(f.temp.path(), [group, subcommand, "--project", project]);
        assert!(!result.status.success());
        let error: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(error["message"].as_str().unwrap().contains("run qa check"));
        assert_eq!(fs::read(&plan_path).unwrap(), before);
        assert_eq!(fs::read(&rounds).ok(), prior_rounds);
        assert_eq!(
            fs::read(f.work.join("project.json")).unwrap(),
            before_project
        );
    }
    assert_eq!(check()[0]["passed"], false);
    let plan = f.ok(["qa", "repair", "--project", project]);
    assert!(!plan["plans"][0]["items"].as_array().unwrap().is_empty());
}

fn strict_repair_fixture() -> Flow {
    strict_repair_pages(1)
}

#[path = "support/log_outcome.rs"]
mod log_outcome;

#[path = "support/visual_repair.rs"]
mod visual_repair;

fn strict_repair_pages(count: usize) -> Flow {
    let f = Flow::new(count);
    f.lock_palette(count);
    f.build_masks(count);
    compose_with_small_drift(&f);
    let mut policy: Value =
        serde_json::from_str(include_str!("../../../config/qa-policy.json")).unwrap();
    policy["thresholds"]["max_palette_oklab_distance"]["value"] = json!(0.0);
    write(f.temp.path().join("strict.json"), &policy);
    let qa = f.ok([
        "qa",
        "check",
        "--project",
        f.project_arg(),
        "--policy",
        "strict.json",
    ]);
    assert_eq!(qa[0]["passed"], false, "{qa}");
    f
}

#[test]
fn identical_recomposition_requires_fresh_qa_before_planning() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    let plan = ["repair", "plan", "--project", project];
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 1);
    let page = f.project().pages[0].clone();
    let rendered = f.work.join(format!("rendered/{}.png", page.page_id));
    let before = fs::read(&rendered).unwrap();
    let review = f.work.join("review");
    let report = review.join(format!("{}.qa.json", page.page_id));
    let rounds = review.join(format!("{}.repair-rounds.json", page.page_id));
    let pending = fs::read(&rounds).unwrap();
    let prior_plan = fs::read(review.join("repair-plan.json")).unwrap();
    compose_with_small_drift(&f);
    assert_ne!(f.project().pages[0].rendered_rev, page.rendered_rev);
    assert_eq!(fs::read(rendered).unwrap(), before);
    for args in [plan, ["qa", "repair", "--project", project]] {
        let result = run(f.temp.path(), args);
        let diagnostic: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(!result.status.success(), "{diagnostic}");
        assert!(
            diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("run qa check")
        );
        assert_eq!(fs::read(&rounds).unwrap(), pending);
        assert_eq!(
            fs::read(review.join("repair-plan.json")).unwrap(),
            prior_plan
        );
    }
    // Older reports have pixel hashes but cannot prove which render revision was checked.
    let mut legacy: Value = read(&report);
    legacy.as_object_mut().unwrap().remove("rendered_rev");
    write(&report, &legacy);
    assert!(!run(f.temp.path(), plan).status.success());
    f.ok([
        "qa",
        "check",
        "--project",
        project,
        "--policy",
        "strict.json",
    ]);
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 2);
    let current: Value = read(report);
    assert_eq!(
        current["rendered_rev"],
        f.project().pages[0].rendered_rev.unwrap()
    );
}

#[test]
fn review_pack_recheck_honors_the_persistent_repair_limit() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    let plan = ["repair", "plan", "--project", project];
    let refresh = ["qa", "review-pack", "--project", project];
    for round in 1..=3 {
        let planned = f.ok(plan);
        assert_eq!(planned["plans"][0]["items"][0]["round"], round, "{planned}");
        compose_with_small_drift(&f);
        f.ok(refresh);
        f.ok(refresh);
        f.ok(["resume", "--project", project]);
    }
    assert_eq!(f.ok(plan)["blocked"], true);
}

#[test]
fn a_visual_pass_cannot_waive_the_current_custom_qa_failure() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    f.review_current_qa();
    let output = run(
        f.temp.path(),
        ["export", "--project", project, "--out", "strict.cbz"],
    );
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let diagnostic: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("PALETTE_DRIFT"),
        "{diagnostic}"
    );
    assert!(!f.temp.path().join("strict.cbz").exists());
    // Resetting the check cannot reuse the visual pass for the old set of flagged crops.
    let export = ["export", "--project", project, "--out", "checked.cbz"];
    assert_eq!(
        f.ok(["qa", "check", "--project", project])[0]["passed"],
        true
    );
    assert!(!run(f.temp.path(), export).status.success());
    f.ok(["qa", "review-pack", "--project", project]);
    assert!(!run(f.temp.path(), export).status.success());
    f.review();
    f.ok(export);
}

#[test]
fn removing_a_strict_policy_cannot_turn_a_reviewed_failure_into_a_pass() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    f.review_current_qa();
    let report = f.work.join("review/p00001.qa.json");
    let mut altered: Value = read(&report);
    assert!(
        altered
            .as_object_mut()
            .unwrap()
            .remove("repair_policy")
            .is_some()
    );
    write(&report, &altered);
    let before = fs::read(&report).unwrap();
    let export = ["export", "--project", project, "--out", "book.cbz"];
    assert!(!run(f.temp.path(), export).status.success());
    assert!(!f.temp.path().join("book.cbz").exists());
    for command in ["verify-review", "review-pack"] {
        assert!(
            !run(f.temp.path(), ["qa", command, "--project", project])
                .status
                .success()
        );
    }
    assert_eq!(fs::read(&report).unwrap(), before);

    // A report from before policy hashes must also match a fresh measurement.
    altered
        .as_object_mut()
        .unwrap()
        .remove("repair_policy_sha256");
    write(&report, &altered);
    assert!(!run(f.temp.path(), export).status.success());
    assert!(
        !run(f.temp.path(), ["qa", "verify-review", "--project", project])
            .status
            .success()
    );
    assert!(
        !run(f.temp.path(), ["qa", "review-pack", "--project", project])
            .status
            .success()
    );

    // Early reports have neither a policy digest nor a render revision.
    altered.as_object_mut().unwrap().remove("rendered_rev");
    write(&report, &altered);
    let before = fs::read(&report).unwrap();
    let pack = f.work.join("review/p00001/pack.json");
    let prior_pack = fs::read(&pack).unwrap();
    let refresh = ["qa", "review-pack", "--project", project];
    assert!(!run(f.temp.path(), refresh).status.success());
    assert_eq!(fs::read(&report).unwrap(), before);
    assert_eq!(fs::read(&pack).unwrap(), prior_pack);

    // With the original policy restored the same finding can be refreshed.
    altered["repair_policy"] = read::<Value>(f.temp.path().join("strict.json"));
    write(&report, &altered);
    f.ok(refresh);
    let refreshed: Value = read(&report);
    assert_eq!(refreshed["passed"], false);
    assert!(refreshed["rendered_rev"].is_u64());
    assert!(refreshed["repair_policy_sha256"].is_string());

    // A previously reviewed pack cannot supply the missing policy by itself.
    fs::remove_file(&report).unwrap();
    assert!(
        !run(f.temp.path(), ["qa", "review-pack", "--project", project])
            .status
            .success()
    );
    assert!(!report.exists());

    // An explicit check selects the built-in policy again.
    f.review();
    f.ok(export);
}

#[test]
fn a_failed_receipt_update_cannot_leave_a_new_report_with_an_old_round() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    let plan = ["repair", "plan", "--project", project];
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 1);
    let report = f.work.join("review/p00001.qa.json");
    let rounds = f.work.join("review/p00001.repair-rounds.json");
    let old_report = fs::read(&report).unwrap();
    let pending = fs::read(&rounds).unwrap();
    compose_with_small_drift(&f);
    fs::write(&rounds, b"{").unwrap();
    let check = [
        "qa",
        "check",
        "--project",
        project,
        "--policy",
        "strict.json",
    ];
    assert!(!run(f.temp.path(), check).status.success());
    assert_eq!(fs::read(&rounds).unwrap(), b"{");
    assert_eq!(fs::read(&report).unwrap(), old_report);
    fs::write(&rounds, &pending).unwrap();
    assert!(!run(f.temp.path(), plan).status.success());
    f.ok(check);
    let completed = fs::read(&rounds).unwrap();
    // A previous version could stop between saving the report and retiring the round.
    fs::write(&rounds, &pending).unwrap();
    assert!(!run(f.temp.path(), plan).status.success());
    assert_eq!(fs::read(&rounds).unwrap(), pending);
    f.ok(check);
    assert_eq!(fs::read(&rounds).unwrap(), completed);
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 2);
}

#[test]
fn a_failed_review_pack_preserves_pending_repairs_until_a_valid_retry() {
    let f = strict_repair_fixture();
    let project = f.project_arg();
    let plan = ["repair", "plan", "--project", project];
    let refresh = ["qa", "review-pack", "--project", project];
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 1);
    let report = f.work.join("review/p00001.qa.json");
    let rounds = f.work.join("review/p00001.repair-rounds.json");
    let old_report = fs::read(&report).unwrap();
    let pending = fs::read(&rounds).unwrap();
    compose_with_small_drift(&f);
    let mask = f.work.join("masks/p00001.json");
    let original = fs::read(&mask).unwrap();
    fs::remove_file(&mask).unwrap();
    assert!(!run(f.temp.path(), refresh).status.success());
    assert_eq!(fs::read(&rounds).unwrap(), pending);
    assert_eq!(fs::read(&report).unwrap(), old_report);

    let checked = f.ok([
        "qa",
        "check",
        "--project",
        project,
        "--policy",
        "strict.json",
    ]);
    assert_eq!(checked[0]["hard_gate_failures"][0]["code"], "STALE_RECEIPT");
    assert_eq!(fs::read(&rounds).unwrap(), pending);
    fs::write(&mask, original).unwrap();
    f.ok(refresh);
    let completed = fs::read(&rounds).unwrap();
    let receipt: Value = serde_json::from_slice(&completed).unwrap();
    assert!(receipt["pending"].is_null());
    assert_eq!(receipt["completed"].as_array().unwrap().len(), 1);
    assert_eq!(
        receipt["completed"][0]["qa_report_sha256"],
        json!(Sha256Digest::from_file(&report).unwrap())
    );
    f.ok(refresh);
    assert_eq!(fs::read(&rounds).unwrap(), completed);
    assert_eq!(f.ok(plan)["plans"][0]["items"][0]["round"], 2);
}

#[test]
fn a_later_pack_failure_rolls_back_earlier_images_and_receipts() {
    let f = strict_repair_pages(2);
    let project = f.project_arg();
    let refresh = ["qa", "review-pack", "--project", project];
    f.ok(["repair", "plan", "--project", project]);
    compose_with_small_drift(&f);
    let review = f.work.join("review");
    let report = review.join("p00001.qa.json");
    let rounds = review.join("p00001.repair-rounds.json");
    let old_report = fs::read(&report).unwrap();
    let pending = fs::read(&rounds).unwrap();
    let comparison = review.join("p00001/comparison.png");
    fs::create_dir_all(review.join("p00001")).unwrap();
    fs::write(&comparison, b"earlier comparison").unwrap();
    let mask = f.work.join("masks/p00002.json");
    let original = fs::read(&mask).unwrap();
    fs::remove_file(&mask).unwrap();
    assert!(!run(f.temp.path(), refresh).status.success());
    assert_eq!(fs::read(&rounds).unwrap(), pending);
    assert_eq!(fs::read(&report).unwrap(), old_report);
    assert_eq!(fs::read(&comparison).unwrap(), b"earlier comparison");
    assert!(!review.join("p00001/pack.json").exists());
    assert!(!review.join("p00001/flag-0001.png").exists());
    fs::write(&mask, original).unwrap();
    f.ok(refresh);
    assert!(review.join("p00001/pack.json").is_file());
    let receipts: Value = read(&rounds);
    assert_eq!(receipts["completed"].as_array().unwrap().len(), 1);
}
