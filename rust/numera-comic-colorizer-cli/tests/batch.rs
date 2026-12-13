mod support;

use colorizer_ir::Sha256Digest;
use serde_json::{Value, json};
use std::{fs, path::Path};
use support::{chapter, ok, read, run};

const PLAN: &str = "book/work/parallel/plan.json";
const MERGED: &str = "book/work/parallel/merged.json";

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
        changed["plan"]["shards"] = shards;
        fs::write(dir.join(PLAN), changed.to_string()).unwrap();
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
