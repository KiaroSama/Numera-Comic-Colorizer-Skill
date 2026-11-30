#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::{MaskSet, Sha256Digest};
use flow::{Flow, write};
use serde_json::{Value, json};
use support::{read, run};

#[test]
fn spaced_approved_hints_count_coverage_once_per_label() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let project = f.project();
    let page = project.pages[0].page_id.as_str();
    let single = f.ok([
        "masks",
        "hints",
        "--project",
        f.project_arg(),
        "--page",
        page,
    ]);
    let spaced = f.ok([
        "masks",
        "hints",
        "--project",
        f.project_arg(),
        "--page",
        page,
        "--spacing",
        "5",
    ]);
    let hints = spaced["hints"].as_array().unwrap();
    assert_eq!(single["hints"].as_array().unwrap().len(), 1);
    assert!(hints.len() > 1);
    assert_eq!(hints[0], single["hints"][0]);
    assert_eq!(spaced["coverage"], single["coverage"]);
    for hint in hints {
        assert_eq!(hint["region_id"], single["hints"][0]["region_id"]);
        assert_eq!(hint["srgb"], single["hints"][0]["srgb"]);
    }
    assert!(
        !run(
            f.temp.path(),
            [
                "masks",
                "hints",
                "--project",
                f.project_arg(),
                "--page",
                page,
                "--spacing",
                "0",
            ]
        )
        .status
        .success()
    );
}

#[test]
fn detector_geometry_is_reviewable_and_invalidates_only_affected_region_bindings() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    let page = &f.project().pages[0];
    let id = page.page_id.as_str();
    let hints = ["masks", "hints", "--project", f.project_arg(), "--page", id];
    let before = f.ok(hints);
    assert_eq!(before["coverage"]["unhinted_active_pixels"], 0);
    let first_hint = &before["hints"][0];
    assert_eq!(first_hint["swatch_key"], "cloth.base");
    assert_eq!(first_hint["srgb"], json!([252, 255, 255]));
    let (x, y) = (
        first_hint["xy"][0].as_u64().unwrap(),
        first_hint["xy"][1].as_u64().unwrap(),
    );
    let current: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let mut proposals = json!({"schema_version":1,"page_id":id,"source_sha256":page.canonical_sha256,
        "mask_sha256":current.mask_sha256,"width":page.width,"height":page.height,
        "detections":[{"kind":"bubble","bounds":[x,y,1,1]},
        {"kind":"text_free","bounds":[x,y,1,1]},{"kind":"text_bubble","bounds":[0,0,1,1]},
        {"kind":"uncertain_region","runs":[[x,y,1]]}]});
    let cli = [
        "masks",
        "import-detections",
        "--project",
        f.project_arg(),
        "--page",
        id,
        "--manifest",
        "proposals.json",
    ];
    write(f.temp.path().join("proposals.json"), &proposals);
    let result = f.ok(cli);
    assert_eq!(result[0]["masks"]["revision"], current.revision + 1);
    assert_eq!(
        result[0]["masks"]["coverage"]["uncertain_pixels"],
        current.coverage.uncertain_pixels + 1
    );
    assert_eq!(
        result[0]["masks"]["coverage"]["protected_pixels"],
        current.coverage.protected_pixels
    );
    assert!(f.project().pages[0].rendered_rev.is_none());
    assert_eq!(f.ok(hints)["hints"], json!([]));
    let imported: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let sample = |path: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(path.as_str()))
            .unwrap()
            .into_luma8()
            .get_pixel(x as u32, y as u32)[0]
    };
    assert_eq!(
        (
            sample(&imported.u_relpath),
            sample(&imported.e_relpath),
            sample(&imported.p_relpath),
            sample(&imported.a_relpath)
        ),
        (255, 0, 0, 0)
    );
    assert!(!run(f.temp.path(), cli).status.success());

    proposals["mask_sha256"] = json!(imported.mask_sha256);
    proposals["detections"][3]["runs"] = json!([[u32::MAX, 0, 2]]);
    write(f.temp.path().join("proposals.json"), &proposals);
    let project_before = std::fs::read(f.work.join("project.json")).unwrap();
    assert!(!run(f.temp.path(), cli).status.success());
    assert_eq!(
        std::fs::read(f.work.join("project.json")).unwrap(),
        project_before
    );
    let full_page = json!({"kind":"bubble","bounds":[0,0,page.width,page.height]});
    for invalid in [
        json!(vec![full_page; 9]),
        json!([{"kind":"bubble","bounds":[0,0,1,1],"approved":true}]),
        json!([{"kind":"uncertain_region","runs":[]}]),
    ] {
        proposals["detections"] = invalid;
        write(f.temp.path().join("proposals.json"), &proposals);
        assert!(!run(f.temp.path(), cli).status.success());
        assert_eq!(
            std::fs::read(f.work.join("project.json")).unwrap(),
            project_before
        );
    }
    proposals["detections"] = json!([{"kind":"uncertain_region","runs":[[x,y,1]]}]);
    write(f.temp.path().join("proposals.json"), &proposals);
    assert_eq!(f.ok(cli)[0]["changed"], false);
    assert_eq!(
        std::fs::read(f.work.join("project.json")).unwrap(),
        project_before
    );
    let rebuilt = f.ok(["masks", "build", "--project", f.project_arg(), "--page", id]);
    let rebuilt: MaskSet = serde_json::from_value(rebuilt[0]["masks"].clone()).unwrap();
    assert_eq!(
        sample(&rebuilt.u_relpath),
        255,
        "rebuilding must retain imported uncertainty"
    );
    f.resolve_masks(id, "character-1");
    f.compose();
    let original = image::open(f.work.join(page.canonical_relpath.as_str()))
        .unwrap()
        .into_rgba8();
    let output = image::open(f.work.join(format!("rendered/{id}.png")))
        .unwrap()
        .into_rgba8();
    assert_eq!(original.dimensions(), output.dimensions());
    assert_eq!(
        original.get_pixel(x as u32, y as u32),
        output.get_pixel(x as u32, y as u32)
    );
}

#[test]
fn refine_runs_on_current_masks_and_hints_reject_stale_palette_or_source() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let project = f.project();
    let p = &project.pages[0];
    let id = p.page_id.as_str();
    let refine = [
        "masks",
        "refine",
        "--project",
        f.project_arg(),
        "--page",
        id,
        "--radius",
        "1",
    ];
    assert_eq!(f.ok(refine)[0]["changed"], false);
    let hints = ["masks", "hints", "--project", f.project_arg(), "--page", id];
    let bible_path = f.work.join("color-bible.json");
    let bible: Value = read(&bible_path);
    let mut stale = bible.clone();
    stale["content_sha256"] = json!(Sha256Digest::from_bytes(b"unrelated"));
    write(&bible_path, &stale);
    assert!(!run(f.temp.path(), hints).status.success());
    write(&bible_path, &bible);
    let canonical = f.work.join(p.canonical_relpath.as_str());
    std::fs::write(canonical, b"changed").unwrap();
    assert!(!run(f.temp.path(), hints).status.success());
}

#[test]
fn actual_split_keeps_other_swatches_and_leaves_both_new_flats_unresolved() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let page = &f.project().pages[0];
    let id = page.page_id.as_str();
    let current: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let plane = |p: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(p.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let mut e = plane(&current.e_relpath);
    let mut u = plane(&current.u_relpath);
    let mut a = plane(&current.a_relpath);
    let mut labels = vec![0u16; e.len()];
    for i in 0..e.len() {
        if e[i] == 0 {
            continue;
        }
        let x = i % 32;
        let y = i / 32;
        if x == 10 && y != 14 {
            e[i] = 0;
            u[i] = 255;
            a[i] = 0;
        } else {
            labels[i] = if x < 23 { 7 } else { 42 };
        }
    }
    write(
        f.temp.path().join("split.json"),
        &json!({"width":32,"height":24,"p":plane(&current.p_relpath),"e":e,"a":a,"u":u,"r":labels}),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        id,
        "--override",
        "split.json",
    ]);
    f.resolve_masks(id, "character-1");
    let hints = ["masks", "hints", "--project", f.project_arg(), "--page", id];
    // Give each numeric anchor a distinct reference so stale job inputs are observable.
    let bank_path = f.work.join("references/bank.json");
    let mut bank: colorizer_ir::ReferenceBankFile = read(&bank_path);
    let kept_ref = bank.records[0].ref_id.clone();
    let mut dropped = bank.records[0].clone();
    dropped.ref_id = "split-only".into();
    bank.records.push(dropped);
    write(bank_path, &bank);
    let bible_path = f.work.join("color-bible.json");
    let mut bible: Value = read(&bible_path);
    bible["characters"][0]["anchors"] = json!([
        {"target_region_id":"7","reference_id":"split-only","reference_crop":[0,0,1,1],"swatch_key":"cloth.base","confidence":1.0,"verified":true},
        {"target_region_id":"42","reference_id":kept_ref,"reference_crop":[0,0,1,1],"swatch_key":"cloth.base","confidence":1.0,"verified":true}
    ]);
    let mut bible: colorizer_ir::ColorBible = serde_json::from_value(bible).unwrap();
    bible.content_sha256 = Sha256Digest::from_bytes(
        &serde_json::to_vec(&(bible.revision, &bible.characters)).unwrap(),
    );
    write(&bible_path, &bible);
    let caps = "caps.json";
    write(
        f.temp.path().join(caps),
        &json!({"schema_version":1,"tool_identity":"offline.fixture",
        "observed_utc":"2026-01-01T00:00:00Z","schema_evidence":"fixture","source_edit":"supported",
        "max_references":4,"native_mask":"supported","output_size_control":"supported","original_retrieval":"supported",
        "seed_control":"unsupported","async_jobs":"unsupported"}),
    );
    let jobs = [
        "jobs",
        "prepare",
        "--project",
        f.project_arg(),
        "--capabilities",
        caps,
    ];
    let before_job = f.ok(jobs);
    assert_eq!(
        before_job[0]["region_mappings"].as_array().unwrap().len(),
        2
    );
    assert_eq!(before_job[0]["references"].as_array().unwrap().len(), 2);
    let initial = f.ok(hints);
    assert_eq!(initial["hints"].as_array().unwrap().len(), 2);
    let unaffected = &initial["hints"][1];
    assert_eq!(unaffected["region_id"], 42);
    let split = f.ok([
        "masks",
        "refine",
        "--project",
        f.project_arg(),
        "--page",
        id,
        "--radius",
        "1",
    ]);
    let rows = split[0]["regions"]["regions"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter().filter(|row| row["resolved"] == false).count(),
        2
    );
    assert_eq!(f.ok(hints)["hints"], json!([unaffected]));
    let after_job = f.ok(jobs);
    assert_eq!(after_job[0]["region_mappings"].as_array().unwrap().len(), 1);
    assert_eq!(after_job[0]["region_mappings"][0]["region_id"], "42");
    assert_eq!(after_job[0]["references"].as_array().unwrap().len(), 1);
    assert_eq!(after_job[0]["references"][0]["ref_id"], kept_ref);
    let evidence_path = f.work.join(format!("masks/{id}.regions.json"));
    let mut evidence: Value = read(&evidence_path);
    evidence["mask_rev"] = 0.into();
    write(&evidence_path, &evidence);
    assert!(!run(f.temp.path(), jobs).status.success());
    std::fs::remove_file(evidence_path).unwrap();
    assert!(!run(f.temp.path(), jobs).status.success());
}

#[test]
fn an_oversized_revision_rolls_back_and_keeps_the_page_readable() {
    const LIMIT: usize = 16 * 1024 * 1024;
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let page = &f.project().pages[0];
    let id = page.page_id.as_str();
    let evidence_path = f.work.join(format!("masks/{id}.regions.json"));
    let prior_evidence = std::fs::read(&evidence_path).unwrap();
    let evidence: Value = serde_json::from_slice(&prior_evidence).unwrap();
    let masks: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    for (k, p) in [
        ("p", &masks.p_relpath),
        ("u", &masks.u_relpath),
        ("a", &masks.a_relpath),
        ("e", &masks.e_relpath),
    ] {
        std::fs::copy(f.work.join(p.as_str()), f.temp.path().join(k)).unwrap();
    }
    let mut input = json!({"width":page.width,"height":page.height,"e_png":"e","p_png":"p","a_png":"a","u_png":"u","regions":evidence["regions"]});
    input["regions"][0]["swatch_key"] = json!("");
    let room = LIMIT - serde_json::to_vec(&input).unwrap().len();
    input["regions"][0]["swatch_key"] = json!("a".repeat(room));
    let file = f.temp.path().join("large.json");
    write(&file, &input);
    assert_eq!(std::fs::metadata(file).unwrap().len(), LIMIT as u64);
    let before = f.project().revision;
    let rejected = run(
        f.temp.path(),
        [
            "masks",
            "revise",
            "--project",
            f.project_arg(),
            "--page",
            id,
            "--override",
            "large.json",
        ],
    );
    assert!(
        !rejected.status.success(),
        "oversized evidence must fail the revision"
    );
    let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(error["code"], "BUDGET_EXHAUSTED");
    assert_eq!(f.project().revision, before);
    assert_eq!(std::fs::read(evidence_path).unwrap(), prior_evidence);
    let inspected = f.ok([
        "masks",
        "inspect",
        "--project",
        f.project_arg(),
        "--page",
        id,
    ]);
    assert_eq!(
        inspected[0]["masks"]["mask_sha256"],
        json!(masks.mask_sha256)
    );
    assert!(!f.work.join("artifacts.intent.json").exists());
    assert!(!std::fs::read_dir(f.work.join("masks")).unwrap().any(|f| {
        f.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(&format!("{id}-{}-", masks.revision + 1))
    }));
}

#[test]
fn maximum_label_count_is_readable_when_pretty_printing_exceeds_the_limit() {
    use colorizer_ir::WorkRoot;
    use colorizer_review::{RegionEvidence, RequiredRegion, write_region_evidence};
    const LIMIT: usize = 16 * 1024 * 1024;
    let f = Flow::new(1);
    let page = &f.project().pages[0];
    let root = WorkRoot::open(f.work.parent().unwrap()).unwrap();
    let regions = (1..=u16::MAX)
        .map(|label| {
            let i = u32::from(label) - 1;
            RequiredRegion {
                label,
                bounds: [i % 256 * 20, i / 256 * 20, 18, 18],
                required: true,
                resolved: false,
                character_id: None,
                state_id: None,
                swatch_key: None,
                srgb: None,
            }
        })
        .collect();
    let evidence = RegionEvidence {
        schema_version: 1,
        page_id: page.page_id.clone(),
        mask_rev: 1,
        mask_sha256: Some(Sha256Digest::from_bytes(b"flat labels")),
        regions,
        findings: Vec::new(),
        bubble_bounds: Vec::new(),
        text_bounds: Vec::new(),
    };
    assert!(serde_json::to_vec_pretty(&evidence).unwrap().len() > LIMIT);
    write_region_evidence(&root, &evidence).unwrap();
    let file = f.work.join(format!("masks/{}.regions.json", page.page_id));
    assert!(std::fs::metadata(&file).unwrap().len() <= LIMIT as u64);
    let actual: RegionEvidence = read(file);
    assert_eq!(actual, evidence);
}
