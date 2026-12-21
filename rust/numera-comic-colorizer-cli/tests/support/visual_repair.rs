use super::*;

#[test]
fn reg_visual_repair_current_visual_findings_spend_rechecked_rounds_only() {
    let f = Flow::new(1);
    let p = f.project_arg();
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    f.review();
    let page = f.project().pages[0].page_id.clone();
    let rows: Value = read(f.work.join(format!("masks/{page}.regions.json")));
    let region = rows["regions"][0]["label"].as_u64().unwrap().to_string();
    let mut rejected: Value = read(f.work.join("review/ledger.json"));
    rejected["entries"][0]["verdict"] = json!("fail");
    rejected["entries"][0]["defects"] = json!([
        {"code":"WRONG_CHARACTER_STATE","severity":"hard_fail","page_id":page,"region_id":region,"message":"Visual state mismatch"},
        {"code":"STYLE_DRIFT","severity":"info","page_id":page,"message":"Informational note"}
    ]);
    write(f.temp.path().join("visual.json"), &rejected);
    assert!(
        !run(
            f.temp.path(),
            [
                "qa",
                "verify-review",
                "--project",
                p,
                "--ledger",
                "visual.json"
            ]
        )
        .status
        .success()
    );
    let report = f.work.join(format!("review/{page}.qa.json"));
    let original = fs::read(&report).unwrap();
    let plan = || f.ok(["repair", "plan", "--project", p]);
    for _ in 0..2 {
        let result = plan();
        assert_eq!(
            result["plans"][0]["items"],
            json!([{"region_id":region,"round":1,"disposition":"ready"}])
        );
        assert_eq!(fs::read(&report).unwrap(), original);
    }
    let rounds = f.work.join(format!("review/{page}.repair-rounds.json"));
    assert_eq!(read::<Value>(&rounds)["completed"], json!([]));
    f.compose();
    f.ok(["qa", "check", "--project", p]);
    assert_eq!(
        read::<Value>(&rounds)["completed"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(plan()["plans"][0]["items"], json!([]));
    assert!(
        !run(
            f.temp.path(),
            ["export", "--project", p, "--out", "blocked.cbz"]
        )
        .status
        .success()
    );
    f.review_current_qa();
    f.ok(["export", "--project", p, "--out", "reviewed.cbz"]);
}
