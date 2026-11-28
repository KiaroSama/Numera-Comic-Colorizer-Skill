#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::{ReferenceBankFile, Sha256Digest};
use flow::{Flow, write};
use serde_json::{Value, json};
use std::fs;
use support::read;

#[test]
fn completed_search_submissions_survive_replay_and_planning() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    let palette = f.work.join("color-bible.json");
    let mut unresolved: Value = read(&palette);
    unresolved["characters"][0]["swatches"]["cloth.base"]["status"] = json!("provisional");
    write(palette, &unresolved);
    let plan = || f.ok(["references", "discover", "--project", p]);
    let path = f.work.join("references/search-rounds.json");
    assert_eq!(plan()["search_briefs"][0]["round"], 1);
    assert_eq!(plan()["search_briefs"][0]["round"], 1);
    assert!(!path.exists());

    let bank: ReferenceBankFile = read(f.work.join("references/bank.json"));
    let mut record = serde_json::to_value(&bank.records[0]).unwrap();
    let relpath = "references/new-reference.png";
    image::RgbImage::from_pixel(8, 8, image::Rgb([235, 122, 42]))
        .save(f.work.join(relpath))
        .unwrap();
    record["local_relpath"] = json!(relpath);
    record["ref_id"] = json!("new-reference");
    record["sha256"] = json!(Sha256Digest::from_file(f.work.join(relpath)).unwrap());
    record["character_id"] = json!("character-1");
    record["state_id"] = json!("default");
    write(
        f.temp.path().join("batch.json"),
        &json!({"schema_version": 1, "records": [record]}),
    );
    let manifest = |file| f.ok(["references", "ingest", "--project", p, "--manifest", file]);
    assert_eq!(manifest("batch.json")["added"].as_array().unwrap().len(), 1);
    let first = fs::read(&path).unwrap();
    assert_eq!(plan()["search_briefs"][0]["round"], 2);
    assert_eq!(manifest("batch.json")["added"].as_array().unwrap().len(), 0);
    assert_eq!(fs::read(&path).unwrap(), first);

    write(
        f.temp.path().join("empty.json"),
        &json!({"schema_version": 1, "records": []}),
    );
    manifest("empty.json");
    assert_eq!(fs::read(&path).unwrap(), first);
    let submit = |id| {
        f.ok([
            "references",
            "ingest",
            "--project",
            p,
            "--manifest",
            "empty.json",
            "--record-search-round",
            "character-1",
            "--search-round-id",
            id,
        ])
    };
    submit("completed-2");
    assert_eq!(plan()["search_briefs"][0]["round"], 3);
    let second = fs::read(&path).unwrap();
    submit("completed-2");
    assert_eq!(fs::read(&path).unwrap(), second);
    submit("completed-3");
    assert_eq!(plan()["search_briefs"], json!([]));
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
    assert_eq!(check()[0]["passed"], false);
    assert_eq!(plan()["blocked"], true);
    assert_eq!(plan()["plans"][0]["items"][0]["round"], 3);
    f.compose();
    f.review();
    let receipts: Value = read(path);
    assert_eq!(receipts["completed"].as_array().unwrap().len(), 3);
}
