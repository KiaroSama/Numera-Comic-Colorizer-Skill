#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_ir::Sha256Digest;
use serde_json::{Value, json};
use std::{fs, path::Path};
use support::{chapter, ok, read, run};

const PLAN: &str = "book/work/parallel/plan.json";
const MERGED: &str = "book/work/parallel/merged.json";

#[test]
fn reg_worker_trace_only_the_adopted_render_excludes_its_author() {
    use colorizer_ir::{ReviewMode, WorkRoot};
    use colorizer_review::{ReviewPass, review_entry};
    use flow::{Flow, write};

    let f = Flow::new(2);
    let project = f.project_arg();
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    let before = f.project();
    let page = &before.pages[0];
    let rendered = f.work.join(format!("rendered/{}.png", page.page_id));
    let hash = Sha256Digest::from_file(&rendered).unwrap();
    let authority = json!([{
        "worker_id":"artist", "role":"stage4_color_application",
        "read_only":false, "canonical_writer":false
    }]);
    write(f.temp.path().join("grants.json"), &authority);
    let issued = f.ok([
        "batch",
        "plan",
        "--project",
        project,
        "--shards",
        "1",
        "--assignments",
        "grants.json",
    ]);
    let plan_hash = Sha256Digest::from_file(f.work.join("parallel/plan.json")).unwrap();
    let ids: Vec<_> = before.pages.iter().map(|p| &p.page_id).collect();
    write(
        f.work.join("parallel/shard-0.receipt.json"),
        &json!({
            "plan_sha256":plan_hash, "assignment":{
                "project_id":before.project_id, "project_revision":before.revision,
                "generation":issued["generation"], "worker_id":"artist",
                "role":"stage4_color_application", "read_only":false,
                "canonical_writer":false,"nested":false, "page_ids":ids,
                "dependencies":issued["shard_dependencies"][0]
            }
        }),
    );
    let mut receipt = json!({
        "plan_sha256":plan_hash, "outputs":[{
            "worker_id":"artist", "page_id":page.page_id, "rendered_sha256":hash
        }]
    });
    let file = f.temp.path().join("accepted.json");
    write(&file, &receipt);
    let args = [
        "compose",
        "--project",
        project,
        "--device",
        "cpu",
        "--adopt",
        "accepted.json",
    ];
    let reject = || {
        assert!(!run(f.temp.path(), args).status.success());
        assert_eq!(f.project().revision, before.revision);
        assert_eq!(Sha256Digest::from_file(&rendered).unwrap(), hash);
    };
    reject();
    f.ok(["batch", "merge", "--project", project]);
    for (field, value) in [
        ("worker_id", json!("someone-else")),
        ("rendered_sha256", json!(Sha256Digest::from_bytes(b"wrong"))),
        ("page_id", json!(before.pages[2].page_id)),
    ] {
        let saved = receipt["outputs"][0][field].take();
        receipt["outputs"][0][field] = value;
        write(&file, &receipt);
        reject();
        receipt["outputs"][0][field] = saved;
    }
    write(&file, &receipt);
    f.ok(args);
    assert!(!run(f.temp.path(), args).status.success());
    let root = WorkRoot::open(f.temp.path().join(project)).unwrap();
    f.ok(["qa", "check", "--project", project]);
    f.ok(["qa", "review-pack", "--project", project]);
    let current = f.project();
    let review = |i: usize, worker| {
        review_entry(
            &current,
            &root,
            &current.pages[i].page_id,
            &ReviewPass {
                run_id: "review",
                item_id: "full_page",
                mode: ReviewMode::IndependentAgent,
                worker_id: Some(worker),
            },
        )
    };
    assert!(
        review(0, "artist")
            .unwrap_err()
            .to_string()
            .contains("render author")
    );
    review(0, "other").unwrap();
    review(1, "artist").unwrap();
}

fn imported(pages: usize) -> tempfile::TempDir {
    let (temp, input) = chapter().unwrap();
    for i in 0..pages {
        let mut art = image::GrayImage::from_pixel(32, 24, image::Luma([230]));
        for x in 0..32 {
            art.put_pixel(x, 0, image::Luma([0]));
        }
        art.save(input.join(format!("page-{i}.png"))).unwrap();
    }
    ok(
        temp.path(),
        ["import", input.to_str().unwrap(), "--out", "book"],
    );
    temp
}

fn plan(dir: &Path) -> Value {
    let result = ok(dir, ["batch", "plan", "--project", "book"]);
    assert_eq!(ok(dir, ["batch", "status", "--project", "book"]), result);
    result
}

fn receipts(dir: &Path, plan: &Value) {
    let project: Value = read(dir.join("book/work/project.json"));
    let pages = project["pages"].as_array().unwrap();
    let hash = Sha256Digest::from_file(dir.join(PLAN)).unwrap();
    for shard in plan["plan"]["shards"].as_array().unwrap() {
        let i = shard["index"].as_u64().unwrap() as usize;
        let first = shard["first_page"].as_u64().unwrap() as usize;
        let count = shard["page_count"].as_u64().unwrap() as usize;
        let ids: Vec<_> = pages
            .iter()
            .skip(first)
            .take(count)
            .map(|p| &p["page_id"])
            .collect();
        let receipt = json!({
            "plan_sha256": hash,
            "assignment": {
                "project_id": project["project_id"], "project_revision": project["revision"],
                "generation": plan["generation"], "worker_id": "reader",
                "role": "stage5a_adversarial_reviewer", "read_only": true,
                "canonical_writer": false, "nested": false,
                "page_ids": ids, "dependencies": plan["shard_dependencies"][i]
            }
        });
        fs::write(
            dir.join(format!("book/work/parallel/shard-{i}.receipt.json")),
            receipt.to_string(),
        )
        .unwrap();
    }
}

fn reject(dir: &Path) {
    let before = fs::read(dir.join(MERGED)).ok();
    assert!(
        !run(dir, ["batch", "merge", "--project", "book"])
            .status
            .success()
    );
    assert_eq!(fs::read(dir.join(MERGED)).ok(), before);
}

#[test]
fn reg_cast_shards_bind_approval_before_a_palette_exists() {
    let temp = imported(1);
    let dir = temp.path();
    let approve = || {
        let packet = ok(dir, ["cast", "approval-packet", "--project", "book"]);
        fs::write(
            dir.join("decision.json"),
            json!({
                "schema_version":1,"packet_sha256":packet["packet_sha256"],"human_id":"fixture",
                "evidence":"The fixture approved the packet.","decision":"accept"
            })
            .to_string(),
        )
        .unwrap();
        ok(
            dir,
            [
                "cast",
                "human-approve",
                "--project",
                "book",
                "--receipt",
                "decision.json",
            ],
        );
    };
    let scope = |prop| {
        fs::write(dir.join("roster.json"), json!({
            "schema_version":1,"appearances":[],"non_cast_props":[{"character_id":prop,"state_id":"base"}]
        }).to_string()).unwrap();
        ok(
            dir,
            [
                "cast",
                "scope",
                "--project",
                "book",
                "--roster",
                "roster.json",
            ],
        );
    };
    scope("lamp");
    let pending = plan(dir);
    receipts(dir, &pending);
    let merge = || ok(dir, ["batch", "merge", "--project", "book"]);
    merge();
    approve();
    reject(dir);
    let approved = plan(dir);
    assert_eq!(approved["revision"], pending["revision"]);
    receipts(dir, &approved);
    merge();
    scope("lantern");
    approve();
    reject(dir);
    let next = plan(dir);
    assert_eq!(next["revision"], approved["revision"]);
    receipts(dir, &next);
    let merged = merge();
    assert_eq!(merge(), merged);
}

#[test]
fn merge_rejects_noncanonical_partitions_even_when_receipts_hash_the_altered_plan() {
    let temp = imported(3);
    let dir = temp.path();
    let valid = plan(dir);
    let a = &valid["plan"]["shards"][0];
    let b = &valid["plan"]["shards"][1];
    let gap = json!({"index":0,"first_page":0,"page_count":1});
    let empty = json!({"index":0,"first_page":0,"page_count":0});
    for shards in [
        json!([]),
        json!([a]),
        json!([a, a]),
        json!([b, a]),
        json!([gap, b]),
        json!([empty, b]),
        json!([a, b, a]),
    ] {
        let mut changed = valid.clone();
        let count = shards.as_array().unwrap().len();
        changed["plan"]["shards"] = shards;
        for key in ["assignments", "shard_dependencies"] {
            let initial = changed[key][0].clone();
            changed[key].as_array_mut().unwrap().resize(count, initial);
        }
        fs::write(dir.join(PLAN), changed.to_string()).unwrap();
        // Bind every other record to the malformed plan so only the
        // canonical partition check can reject the missing page up front.
        let issued = json!({
            "generation":changed["generation"],
            "plan_sha256":Sha256Digest::from_file(dir.join(PLAN)).unwrap()
        });
        fs::write(
            dir.join("book/work/batch-generation.json"),
            issued.to_string(),
        )
        .unwrap();
        receipts(dir, &changed);
        reject(dir);
    }
}

#[test]
fn a_new_plan_invalidates_old_receipts_without_changing_the_project() {
    let temp = imported(3);
    let dir = temp.path();
    let first = plan(dir);
    receipts(dir, &first);
    let merge = || ok(dir, ["batch", "merge", "--project", "book"]);
    assert_eq!(merge()[0]["page_ids"], json!(["p00001", "p00002"]));
    let second = plan(dir);
    assert_eq!(second["revision"], first["revision"]);
    assert!(second["generation"].as_u64().unwrap() > first["generation"].as_u64().unwrap());
    reject(dir);
    receipts(dir, &second);
    let file = dir.join("book/work/parallel/shard-0.receipt.json");
    let good: Value = read(&file);
    for (key, bad) in [
        ("generation", first["generation"].clone()),
        ("dependencies", json!({"source":"f".repeat(64)})),
        ("page_ids", json!(["p00002", "p00001"])),
        ("canonical_writer", json!(true)),
    ] {
        let mut modified = good.clone();
        modified["assignment"][key] = bad;
        fs::write(&file, modified.to_string()).unwrap();
        reject(dir);
    }
    fs::remove_file(file).unwrap();
    reject(dir);
    receipts(dir, &second);
    assert_eq!(merge()[1]["page_ids"], json!(["p00003"]));
}

#[test]
fn clamped_plan_checks_current_inputs_and_has_a_clear_upgrade_path() {
    let temp = imported(1);
    let dir = temp.path();
    ok(dir, ["masks", "build", "--project", "book"]);
    let p = plan(dir);
    assert!(p["plan"]["diagnostic"].is_string());
    receipts(dir, &p);
    let mask: Value = read(dir.join("book/work/masks/p00001.json"));
    for name in [
        "source/p00001.png",
        "masks/p00001.json",
        mask["p_relpath"].as_str().unwrap(),
        "regions/p00001.json",
    ] {
        let file = dir.join("book/work").join(name);
        let before = fs::read(&file).unwrap();
        fs::write(&file, b"changed").unwrap();
        reject(dir);
        assert!(
            !run(dir, ["batch", "plan", "--project", "book"])
                .status
                .success()
        );
        fs::write(&file, before).unwrap();
    }
    assert_eq!(
        ok(
            dir,
            ["batch", "merge", "--project", "book", "--shards", "2"]
        )[0]["page_ids"],
        json!(["p00001"])
    );
    let old = json!({"revision":p["revision"],"plan":p["plan"],"page_digests":p["page_digests"]});
    fs::write(dir.join(PLAN), old.to_string()).unwrap();
    assert_eq!(ok(dir, ["batch", "status", "--project", "book"]), old);
    reject(dir);
    let fresh = plan(dir);
    receipts(dir, &fresh);
    ok(dir, ["batch", "merge", "--project", "book"]);
}

#[test]
fn restoring_an_older_plan_cannot_resurrect_its_receipts() {
    let temp = imported(3);
    let dir = temp.path();
    let first = plan(dir);
    let old = fs::read(dir.join(PLAN)).unwrap();
    receipts(dir, &first);
    ok(dir, ["batch", "merge", "--project", "book"]);
    let second = plan(dir);
    let current = fs::read(dir.join(PLAN)).unwrap();
    fs::write(dir.join(PLAN), old).unwrap();
    reject(dir);
    // Even a different valid partition and matching new receipts need a new issue.
    let mut swapped = second.clone();
    swapped["plan"]["shards"] = json!([{"index":0,"first_page":0,"page_count":3}]);
    fs::write(dir.join(PLAN), swapped.to_string()).unwrap();
    receipts(dir, &swapped);
    reject(dir);
    fs::write(dir.join(PLAN), current).unwrap();
    receipts(dir, &second);
    ok(dir, ["batch", "merge", "--project", "book"]);
    fs::write(dir.join(PLAN), json!({"generation": u64::MAX}).to_string()).unwrap();
    let recovered = plan(dir);
    assert!(recovered["generation"].as_u64() > second["generation"].as_u64());
    reject(dir);
    receipts(dir, &recovered);
    ok(dir, ["batch", "merge", "--project", "book"]);
}

#[test]
fn a_merged_generation_allows_identical_retries_but_no_late_reassignment() {
    let temp = imported(3);
    let dir = temp.path();
    let first = plan(dir);
    receipts(dir, &first);
    let merge = || ok(dir, ["batch", "merge", "--project", "book"]);
    let result = merge();
    assert_eq!(merge(), result);
    let replace = || {
        let file = dir.join("book/work/parallel/shard-0.receipt.json");
        let mut changed: Value = read(&file);
        changed["assignment"]["worker_id"] = json!("replacement");
        fs::write(file, changed.to_string()).unwrap();
    };
    replace();
    reject(dir);
    fs::remove_file(dir.join(MERGED)).unwrap();
    reject(dir);
    receipts(dir, &first);
    assert_eq!(merge(), result);
    let next = plan(dir);
    receipts(dir, &next);
    replace();
    assert_eq!(merge()[0]["worker_id"], "replacement");
}

#[test]
fn plan_pins_the_assigned_role_and_writer_before_publication() {
    let temp = imported(3);
    let dir = temp.path();
    let initial = plan(dir);
    receipts(dir, &initial);
    let f = dir.join("book/work/parallel/shard-0.receipt.json");
    let mut edited: Value = read(&f);
    edited["assignment"]["role"] = json!("stage6_final_delivery");
    edited["assignment"]["read_only"] = json!(false);
    fs::write(&f, edited.to_string()).unwrap();
    reject(dir);
    let writer = json!({"worker_id":"coordinator","role":"stage6_final_delivery",
        "canonical_writer":true,"read_only":false});
    let reader = json!({"worker_id":"reader","role":"stage5a_adversarial_reviewer",
        "canonical_writer":false,"read_only":true});
    let args = [
        "batch",
        "plan",
        "--project",
        "book",
        "--assignments",
        "roles.json",
    ];
    let prev = fs::read(dir.join(PLAN)).unwrap();
    for roles in [
        json!([writer]),
        json!([writer, writer]),
        json!([reader, reader, reader]),
    ] {
        fs::write(dir.join("roles.json"), roles.to_string()).unwrap();
        assert!(!run(dir, args).status.success());
        assert_eq!(fs::read(dir.join(PLAN)).unwrap(), prev);
    }
    fs::write(dir.join("roles.json"), json!([writer, reader]).to_string()).unwrap();
    let assigned = ok(dir, args);
    receipts(dir, &assigned);
    reject(dir);
    let mut receipt: Value = read(&f);
    for (k, v) in writer.as_object().unwrap() {
        receipt["assignment"][k] = v.clone();
    }
    fs::write(&f, receipt.to_string()).unwrap();
    let result = ok(dir, ["batch", "merge", "--project", "book"]);
    assert_eq!(result[0]["worker_id"], "coordinator");
    receipt["assignment"]["canonical_writer"] = json!(false);
    fs::write(&f, receipt.to_string()).unwrap();
    reject(dir);
}

#[test]
fn batch_checks_approved_images_even_before_a_palette_cites_them() {
    let temp = imported(2);
    let dir = temp.path();
    let work = dir.join("book/work");
    let file = work.join("references/costume.png");
    let original = fs::read(work.join("source/p00001.png")).unwrap();
    fs::write(&file, &original).unwrap();
    let approved = json!({
        "ref_id":"costume", "local_relpath":"references/costume.png",
        "sha256":Sha256Digest::from_bytes(&original), "source_type":"user_locked",
        "priority":0, "retrieved_utc":"2026-12-14T00:00:00Z", "status":"approved"
    });
    let mut unselected = approved.clone();
    unselected["ref_id"] = json!("unselected");
    unselected["local_relpath"] = json!("references/missing.png");
    unselected["status"] = json!("provisional");
    fs::write(
        work.join("references/bank.json"),
        json!({"schema_version":1,"records":[approved,unselected]}).to_string(),
    )
    .unwrap();
    let issued = plan(dir);
    receipts(dir, &issued);
    let merge = || ok(dir, ["batch", "merge", "--project", "book"]);
    let previous = merge();
    fs::write(&file, b"edited").unwrap();
    reject(dir);
    assert!(
        !run(dir, ["batch", "plan", "--project", "book"])
            .status
            .success()
    );
    fs::write(&file, original).unwrap();
    assert_eq!(merge(), previous);
}

#[test]
fn plan_and_merge_require_live_palette_materials_and_render_inputs() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    let file = |name| example.join(name).to_str().unwrap().to_owned();
    ok(dir, ["import", &file("page.png"), "--out", "book"]);
    ok(dir, ["masks", "build", "--project", "book"]);
    let work = dir.join("book/work");
    fs::copy(example.join("sheet.png"), work.join("references/sheet.png")).unwrap();
    ok(
        dir,
        [
            "references",
            "correspondence-prepare",
            "--project",
            "book",
            "--sources",
            &file("sources.json"),
            "--page",
            "p00001",
        ],
    );
    ok(
        dir,
        [
            "references",
            "correspondence-import",
            "--project",
            "book",
            "--proposal",
            &file("result.json"),
        ],
    );
    ok(dir, ["palette", "lock", "--project", "book"]);
    ok(
        dir,
        [
            "compose",
            "--mode",
            "region-flat",
            "--project",
            "book",
            "--device",
            "cpu",
        ],
    );
    let p = plan(dir);
    receipts(dir, &p);
    let merge = || ok(dir, ["batch", "merge", "--project", "book"]);
    merge();
    let bank: Value = read(work.join("references/bank.json"));
    let project: Value = read(work.join("project.json"));
    let layer: Value = read(work.join("layers/p00001.json"));
    let plan_bytes = fs::read(dir.join(PLAN)).unwrap();
    for name in [
        bank["records"][0]["local_relpath"].as_str().unwrap(),
        layer["alpha_relpath"].as_str().unwrap(),
        layer["field_relpath"].as_str().unwrap(),
        "rendered/p00001.png",
        "rendered/p00001.evidence.json",
        project["pages"][0]["canonical_relpath"].as_str().unwrap(),
        project["pages"][0]["original_relpath"].as_str().unwrap(),
        "regions/p00001.json",
        "masks/p00001.regions.json",
        "style-lock.json",
        "scene-context.json",
        "color-bible.json",
    ] {
        let path = work.join(name);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        reject(dir);
        assert!(
            !run(dir, ["batch", "plan", "--project", "book"])
                .status
                .success()
        );
        fs::write(&path, b"changed").unwrap();
        reject(dir);
        assert!(
            !run(dir, ["batch", "plan", "--project", "book"])
                .status
                .success()
        );
        assert_eq!(fs::read(dir.join(PLAN)).unwrap(), plan_bytes);
        fs::write(&path, original).unwrap();
        assert_eq!(merge()[0]["page_ids"], json!(["p00001"]));
    }
}
