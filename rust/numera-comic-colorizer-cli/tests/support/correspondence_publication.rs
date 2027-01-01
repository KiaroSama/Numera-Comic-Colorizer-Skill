use super::*;

fn single_label_packet(f: &Flow, number: u8) -> (Value, Value) {
    let receipt = f.ok([
        "references",
        "correspondence-prepare",
        "--project",
        f.project_arg(),
        "--page",
        f.project().pages[0].page_id.as_str(),
        "--sources",
        "catalog.json",
        "--batch-size",
        "1",
        "--batch",
        &number.to_string(),
    ]);
    let req = support::read(f.work.join(receipt["request_path"].as_str().unwrap()));
    (receipt, req)
}

fn batch(f: &Flow, number: u8, part: &str, crop: [u32; 4]) -> Output {
    let (receipt, req) = single_label_packet(f, number);
    let mut a = assignment(&req);
    a["part"] = json!(part);
    a["references"][0]["crop"] = json!(crop);
    import(f, &result(&receipt, vec![a], vec![]))
}

fn bank(f: &Flow, name: &str) -> Vec<Value> {
    let path = f.work.join(name);
    if !path.exists() {
        return vec![];
    }
    support::read::<Value>(path)["records"]
        .as_array()
        .unwrap()
        .clone()
}

fn success(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn approval_promotes_only_used_pending_crops_in_the_palette_transaction() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let first = success(batch(&f, 1, "coat", [0, 0, 1, 1]));
    let kept = first["proposal"]["characters"][0]["swatches"]["coat"]["evidence_ids"][0].clone();
    let second = success(batch(&f, 2, "scarf", [2, 2, 1, 1]));
    let discarded =
        second["proposal"]["characters"][0]["swatches"]["scarf"]["evidence_ids"][0].clone();
    assert!(bank(&f, "references/bank.json").is_empty());
    let pending = "references/correspondence-materials.json";
    let records = bank(&f, pending);
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r["status"] == "provisional"
        && r["source_type"] == "provisional"
        && r["priority"] == 5));
    // A failed publication cannot mark even an otherwise valid material as approved.
    let mut broken = first["proposal"].clone();
    broken["characters"][0]["anchors"][0]["scope"]["target"]["bounds"] = json!([1, 1, 1, 1]);
    write(f.temp.path().join("broken.json"), &broken);
    let failed = support::run(
        f.temp.path(),
        [
            "palette",
            "lock",
            "--project",
            f.project_arg(),
            "--file",
            "broken.json",
        ],
    );
    assert!(!failed.status.success());
    assert!(bank(&f, "references/bank.json").is_empty());
    assert_eq!(records, bank(&f, pending));
    write(f.temp.path().join("reviewed.json"), &first["proposal"]);
    f.ok([
        "palette",
        "lock",
        "--project",
        f.project_arg(),
        "--file",
        "reviewed.json",
    ]);
    let approved = bank(&f, "references/bank.json");
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0]["ref_id"], kept);
    assert_eq!(approved[0]["status"], "approved");
    assert_eq!(approved[0]["source_type"], "user_locked");
    assert_eq!(bank(&f, pending)[0]["ref_id"], discarded);
}

#[test]
fn batches_extend_only_provisional_profiles_and_keep_each_targets_crop() {
    let f = setup();
    revise_labels(&f, |x, _| 1 + (x / 8) as u16);
    let mut sheet = RgbaImage::from_pixel(4, 4, Rgba([22, 70, 130, 255]));
    sheet.put_pixel(1, 0, Rgba([23, 70, 130, 255]));
    sheet.put_pixel(2, 0, Rgba([24, 70, 130, 255]));
    sheet.put_pixel(3, 0, Rgba([232, 10, 15, 255]));
    let path = f.work.join("references/coat.png");
    sheet.save(&path).unwrap();
    let catalog = f.temp.path().join("catalog.json");
    let mut sources: Value = support::read(&catalog);
    sources["sources"][0]["sha256"] = json!(Sha256Digest::from_file(path).unwrap());
    write(catalog, &sources);
    let a = [0, 0, 1, 1];
    let b = [1, 0, 1, 1];
    success(batch(&f, 1, "coat", a));
    assert!(!batch(&f, 2, "coat", [3, 0, 1, 1]).status.success());
    let second = success(batch(&f, 2, "coat", b));
    let state = &second["proposal"]["characters"][0];
    let profile = &state["swatches"]["coat"];
    assert_eq!(profile["materials"].as_array().unwrap().len(), 2);
    assert_eq!(state["anchors"][0]["reference_crop"], json!(a));
    assert_eq!(state["anchors"][1]["reference_crop"], json!(b));
    let third = success(batch(&f, 3, "coat", a));
    assert_eq!(
        third["proposal"]["characters"][0]["swatches"]["coat"],
        *profile
    );
    let locked = f.ok(["palette", "lock", "--project", f.project_arg()]);
    let locked = &locked["palette"]["characters"][0]["swatches"]["coat"];
    assert!(!batch(&f, 4, "coat", [2, 0, 1, 1]).status.success());
    let last = success(batch(&f, 4, "coat", b));
    assert_eq!(
        last["proposal"]["characters"][0]["swatches"]["coat"],
        *locked
    );
    assert_eq!(
        last["proposal"]["characters"][0]["anchors"][3]["reference_crop"],
        json!(b)
    );
    f.ok(["palette", "rebind-materials", "--project", f.project_arg()]);
    assert_eq!(bank(&f, "references/bank.json").len(), 2);
}

#[test]
fn distinct_correspondence_crops_with_identical_pixels_do_not_bias_the_palette() {
    let f = setup();
    revise_labels(&f, |x, _| 1 + (x / 8) as u16);
    let mut sheet = RgbaImage::from_pixel(4, 4, Rgba([22, 70, 130, 255]));
    sheet.put_pixel(1, 0, Rgba([65, 70, 130, 255]));
    let path = f.work.join("references/coat.png");
    sheet.save(&path).unwrap();
    let catalog = f.temp.path().join("catalog.json");
    let mut sources: Value = support::read(&catalog);
    sources["sources"][0]["sha256"] = json!(Sha256Digest::from_file(path).unwrap());
    write(catalog, &sources);
    let a = [0, 0, 1, 1];
    let b = [1, 0, 1, 1];
    let repeated = [2, 0, 1, 1];
    success(batch(&f, 1, "coat", a));
    let second = success(batch(&f, 2, "coat", b));
    let profile = &second["proposal"]["characters"][0]["swatches"]["coat"];
    assert_eq!(profile["srgb"], json!([49, 70, 130]));
    let third = success(batch(&f, 3, "coat", repeated));
    let state = &third["proposal"]["characters"][0];
    let extended = &state["swatches"]["coat"];
    for key in ["srgb", "linear_rgb", "oklab"] {
        assert_eq!(extended[key], profile[key]);
    }
    let materials = extended["materials"].as_array().unwrap();
    assert_eq!(materials.len(), 3);
    assert_eq!(extended["evidence_ids"].as_array().unwrap().len(), 3);
    let find = |crop| {
        materials
            .iter()
            .find(|m| m["source_crop"] == json!(crop))
            .unwrap()
    };
    assert_eq!(find(a)["patch_sha256"], find(repeated)["patch_sha256"]);
    assert_ne!(find(a)["ref_id"], find(repeated)["ref_id"]);
    assert_eq!(state["anchors"][0]["reference_crop"], json!(a));
    assert_eq!(state["anchors"][1]["reference_crop"], json!(b));
    assert_eq!(state["anchors"][2]["reference_crop"], json!(repeated));
    assert_eq!(state["anchors"][2]["reference_id"], find(repeated)["ref_id"]);
}

#[test]
fn mixed_active_support_requires_refinement_without_changing_masks() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let page = &f.project().pages[0];
    let mask_path = f.work.join(format!("masks/{}.json", page.page_id));
    let masks: colorizer_ir::MaskSet = support::read(&mask_path);
    let plane = |p: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(p.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let mut a = plane(&masks.a_relpath);
    let index = a.iter().position(|v| *v != 0).unwrap();
    a[index] = 0;
    write(
        f.temp.path().join("coverage.json"),
        &json!({"width":page.width,"height":page.height,
        "p":plane(&masks.p_relpath),"e":plane(&masks.e_relpath),"u":plane(&masks.u_relpath),"a":a}),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page.page_id.as_str(),
        "--override",
        "coverage.json",
    ]);
    let before = fs::read(&mask_path).unwrap();
    let current: colorizer_ir::MaskSet = support::read(&mask_path);
    let planes = [
        current.p_relpath,
        current.e_relpath,
        current.u_relpath,
        current.a_relpath,
        current.r_relpath,
    ]
    .map(|p| {
        let path = f.work.join(p.as_str());
        let sha = Sha256Digest::from_file(&path).unwrap();
        (path, sha)
    });
    let output = support::run(
        f.temp.path(),
        [
            "references",
            "correspondence-prepare",
            "--project",
            f.project_arg(),
            "--page",
            page.page_id.as_str(),
            "--sources",
            "catalog.json",
        ],
    );
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stdout);
    for expected in [page.page_id.as_str(), "label 1", "masks refine"] {
        assert!(message.contains(expected), "{message}");
    }
    for (path, sha) in planes {
        assert_eq!(Sha256Digest::from_file(path).unwrap(), sha);
    }
    assert_eq!(fs::read(mask_path).unwrap(), before);
    assert!(!f.work.join("references/correspondence").exists());
}

#[test]
fn correspondence_attaches_to_a_manual_material_without_replacing_its_profile() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let page = &f.project().pages[0];
    fs::copy(
        f.work.join("references/coat.png"),
        f.temp.path().join("coat.png"),
    )
    .unwrap();
    write(
        f.temp.path().join("manual.json"),
        &json!({"schema_version":1,"parts":[{
        "character_id":"hero","state_id":"winter","part":"coat","images":[
        {"path":"coat.png","crop":[0,0,1,1]},{"path":"coat.png","crop":[1,1,2,2]}],
        "targets":[{"page_id":page.page_id,"label":1}]}]}),
    );
    let manual = f.ok([
        "references",
        "character-import",
        "--project",
        f.project_arg(),
        "--manifest",
        "manual.json",
    ]);
    let published = bank(&f, "references/bank.json");
    assert_eq!(published.len(), 2);
    assert!(
        published
            .iter()
            .all(|r| r["source_type"] == "user_locked" && r["status"] == "approved")
    );
    assert!(!batch(&f, 2, "coat", [2, 2, 1, 1]).status.success());
    let attached = success(batch(&f, 2, "coat", [1, 1, 2, 2]));
    assert_eq!(
        attached["proposal"]["characters"][0]["swatches"],
        manual["proposal"]["characters"][0]["swatches"]
    );
    assert_eq!(
        attached["proposal"]["characters"][0]["anchors"][1]["reference_crop"],
        json!([1, 1, 2, 2])
    );
    assert_eq!(
        attached["proposal"]["characters"][0]["anchors"][0],
        manual["proposal"]["characters"][0]["anchors"][0]
    );
    assert_eq!(
        attached["proposal"]["characters"][0]["anchors"][0]["confidence"],
        1.0
    );
    assert_eq!(bank(&f, "references/bank.json"), published);
}

#[test]
fn manually_edited_draft_color_is_not_recalculated_from_pending_materials() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let mut draft = success(batch(&f, 1, "coat", [0, 0, 1, 1]))["proposal"].clone();
    draft["characters"][0]["swatches"]["coat"]["srgb"] = json!([30, 60, 150]);
    write(f.temp.path().join("manual-draft.json"), &draft);
    let manual = f.ok([
        "palette",
        "propose",
        "--project",
        f.project_arg(),
        "--file",
        "manual-draft.json",
    ]);
    let path = f.work.join("references/palette-proposal.json");
    let prior_bytes = fs::read(&path).unwrap();
    let attempt = batch(&f, 2, "coat", [1, 1, 2, 2]);
    assert!(!attempt.status.success());
    assert_eq!(fs::read(path).unwrap(), prior_bytes);
    let attached = success(batch(&f, 2, "coat", [0, 0, 1, 1]));
    assert_eq!(
        attached["proposal"]["characters"][0]["swatches"],
        manual["characters"][0]["swatches"]
    );
}

fn fill_to_limit(path: &std::path::Path, part: Option<&str>) {
    const LIMIT: usize = 16 << 20;
    let mut doc: Value = support::read(path);
    let index = doc["records"]
        .as_array()
        .unwrap()
        .iter()
        .position(|r| part.is_none() || r["part"].as_str() == part)
        .unwrap();
    doc["records"][index]["attribution"] = json!("");
    let remaining = LIMIT - serde_json::to_vec_pretty(&doc).unwrap().len();
    doc["records"][index]["attribution"] = Value::String("a".repeat(remaining));
    let bytes = serde_json::to_vec_pretty(&doc).unwrap();
    assert_eq!(bytes.len(), LIMIT);
    fs::write(path, bytes).unwrap();
}

#[test]
fn full_canonical_bank_rejects_manual_materials_without_changing_project_artifacts() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    f.ok(["references", "discover", "--project", f.project_arg()]);
    let published = f.work.join("references/bank.json");
    let original = fs::read(&published).unwrap();
    fill_to_limit(&published, None);
    let before = artifact_hashes(&f);
    fs::copy(
        f.work.join("references/coat.png"),
        f.temp.path().join("coat.png"),
    )
    .unwrap();
    write(
        f.temp.path().join("manual.json"),
        &json!({"schema_version":1,"parts":[{
        "character_id":"hero","state_id":"winter","part":"coat","images":[
        {"path":"coat.png","crop":[0,0,1,1]}],
        "targets":[{"page_id":f.project().pages[0].page_id,"label":1}]}]}),
    );
    let args = [
        "references",
        "character-import",
        "--project",
        f.project_arg(),
        "--manifest",
        "manual.json",
    ];
    let out = support::run(f.temp.path(), args);
    assert!(
        !out.status.success(),
        "manual import published an unreadable bank"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["code"],
        "BUDGET_EXHAUSTED"
    );
    assert_eq!(artifact_hashes(&f), before);
    fs::write(published, original).unwrap();
    assert_eq!(f.ok(args)["added"], 1);
}

#[test]
fn full_canonical_bank_preserves_discovery_crops_and_search_receipts() {
    let f = setup();
    let record = |id: &str, character: &str| {
        json!({"schema_version":1,"records":[{
        "ref_id":id,"local_relpath":"references/coat.png",
        "sha256":Sha256Digest::from_file(f.work.join("references/coat.png")).unwrap(),
        "source_type":"user_locked","priority":0,"retrieved_utc":"2026-12-01T00:00:00Z",
        "crop_rect":[0,0,4,4],"character_id":character,"state_id":"winter","status":"approved"}]})
    };
    write(f.temp.path().join("first.json"), &record("first", "hero"));
    write(f.temp.path().join("next.json"), &record("next", "rival"));
    let p = f.project_arg();
    f.ok([
        "references",
        "ingest",
        "--project",
        p,
        "--manifest",
        "first.json",
    ]);
    let published = f.work.join("references/bank.json");
    let original = fs::read(&published).unwrap();
    fill_to_limit(&published, None);
    let before = artifact_hashes(&f);
    let discover = ["references", "discover", "--project", p];
    let ingest = [
        "references",
        "ingest",
        "--project",
        p,
        "--manifest",
        "next.json",
        "--record-search-round",
        "rival:winter",
        "--search-round-id",
        "round-one",
    ];
    let check = |command: &str, out: Output| {
        assert!(
            !out.status.success(),
            "{command} published an unreadable bank"
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["code"],
            "BUDGET_EXHAUSTED"
        );
        assert_eq!(artifact_hashes(&f), before);
    };
    check("discover", support::run(f.temp.path(), discover));
    check("ingest", support::run(f.temp.path(), ingest));
    fs::write(published, original).unwrap();
    assert_eq!(f.ok(discover)["added"].as_array().unwrap().len(), 1);
    assert_eq!(f.ok(ingest)["added"].as_array().unwrap().len(), 1);
}

#[test]
fn accumulating_material_banks_reject_oversized_writes_and_keep_review_usable() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    f.ok(["references", "discover", "--project", f.project_arg()]);
    // Ordinary bounded imports succeed. Retain the scarf record as discarded evidence.
    let coat = success(batch(&f, 1, "coat", [0, 0, 1, 1]));
    success(batch(&f, 2, "scarf", [1, 1, 2, 2]));
    write(f.temp.path().join("review-coat.json"), &coat["proposal"]);
    f.ok([
        "palette",
        "propose",
        "--project",
        f.project_arg(),
        "--file",
        "review-coat.json",
    ]);

    let pending = f.work.join("references/correspondence-materials.json");
    let published = f.work.join("references/bank.json");
    let original_bank = fs::read(&published).unwrap();
    fill_to_limit(&pending, Some("scarf"));

    let id = f.project().pages[0].page_id.clone();
    let receipt = f.ok([
        "references",
        "correspondence-prepare",
        "--project",
        f.project_arg(),
        "--page",
        id.as_str(),
        "--sources",
        "catalog.json",
        "--batch-size",
        "1",
        "--batch",
        "2",
    ]);
    let request = support::read(f.work.join(receipt["request_path"].as_str().unwrap()));
    let mut a = assignment(&request);
    let unresolved = json!({"page_id":id,"label":a["label"],"reason":"No match established yet."});
    let prior = success(import(&f, &result(&receipt, vec![], vec![unresolved])));
    a["part"] = json!("gloves");
    a["references"][0]["crop"] = json!([0, 0, 3, 2]);
    let mask_path = f.work.join(format!("masks/{id}.json"));
    let masks: colorizer_ir::MaskSet = support::read(&mask_path);
    let mut protected_paths = vec![
        pending.clone(),
        mask_path,
        f.work.join("project.json"),
        f.work.join("references/palette-proposal.json"),
        f.work.join(prior["mapping_path"].as_str().unwrap()),
        f.work.join(format!("masks/{id}.regions.json")),
    ];
    for plane in [
        masks.p_relpath,
        masks.e_relpath,
        masks.u_relpath,
        masks.a_relpath,
        masks.r_relpath,
    ] {
        protected_paths.push(f.work.join(plane.as_str()));
    }
    let state = || {
        protected_paths
            .iter()
            .map(|p| Sha256Digest::from_file(p).unwrap())
            .collect::<Vec<_>>()
    };
    let patches = || {
        fs::read_dir(f.work.join("references"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("material-")
            })
            .map(|p| {
                let sha = Sha256Digest::from_file(&p).unwrap();
                (p, sha)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let saved_state = state();
    let saved_patches = patches();
    let expect_budget = |out: Output| {
        assert!(!out.status.success(), "oversized material bank committed");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["code"],
            "BUDGET_EXHAUSTED"
        );
        assert_eq!(state(), saved_state);
        assert_eq!(patches(), saved_patches);
        assert!(!f.work.join("color-bible.json").exists());
    };
    expect_budget(import(&f, &result(&receipt, vec![a], vec![])));
    assert_eq!(fs::read(&published).unwrap(), original_bank);

    // Promotion must also fit the canonical bank before either bank can be committed.
    fill_to_limit(&published, None);
    let full_bank = Sha256Digest::from_file(&published).unwrap();
    expect_budget(support::run(
        f.temp.path(),
        ["palette", "lock", "--project", f.project_arg()],
    ));
    assert_eq!(Sha256Digest::from_file(&published).unwrap(), full_bank);
    fs::write(published, original_bank).unwrap();
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    assert_eq!(f.project().color_bible_rev, Some(1));
    assert_eq!(
        bank(&f, "references/correspondence-materials.json").len(),
        1
    );
}

fn artifact_hashes(f: &Flow) -> std::collections::BTreeMap<std::path::PathBuf, Sha256Digest> {
    let mut hashes = std::collections::BTreeMap::new();
    let mut paths = [
        "project.json",
        "references",
        "masks",
        "rendered",
        "color-bible.json",
    ]
    .map(|p| f.work.join(p))
    .to_vec();
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
        } else if path.exists() {
            let hash = Sha256Digest::from_file(&path).unwrap();
            hashes.insert(path, hash);
        }
    }
    hashes
}

#[test]
fn final_review_unresolved_decisions_conflict_with_current_draft_anchors_atomically() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    success(batch(&f, 1, "coat", [1, 1, 2, 2]));
    let (receipt, req) = prepare(&f);
    let first = assignment(&req);
    let page = &req["pages"][0];
    let reason = |label: u16| json!({"page_id":page["page_id"],"label":label,"reason":"The two outfits are indistinguishable here."});
    let mut second = first.clone();
    second["label"] = page["regions"][1]["label"].clone();
    second["page_point"] = page["regions"][1]["interior"].clone();
    second["part"] = json!("scarf");
    second["references"][0]["crop"] = json!([0, 0, 3, 2]);

    // An unrelated unresolved label is compatible with the current coat proposal.
    success(import(
        &f,
        &result(&receipt, vec![first.clone()], vec![reason(2)]),
    ));
    let before = artifact_hashes(&f);
    let mut ambiguous = first;
    ambiguous["decision"] = json!("unresolved");
    ambiguous["part"] = json!("cape");
    ambiguous["references"] = json!([]);
    let mixed = result(&receipt, vec![ambiguous, second.clone()], vec![]);
    for proposal in [result(&receipt, vec![], vec![reason(1), reason(2)]), mixed] {
        let out = import(&f, &proposal);
        assert!(
            !out.status.success(),
            "unresolved label retained an active draft anchor"
        );
        let diagnostic: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(diagnostic["code"], "CONFLICT");
        let message = diagnostic["message"].as_str().unwrap();
        for text in [
            page["page_id"].as_str().unwrap(),
            "label 1",
            "draft",
            "palette propose",
        ] {
            assert!(message.contains(text), "{message}");
        }
        assert_eq!(artifact_hashes(&f), before);
    }
    // Correct just the obsolete anchor, then submit the remaining match on a fresh packet.
    let mut draft: Value = support::read(f.work.join("references/palette-proposal.json"));
    draft["characters"][0]["anchors"] = json!([]);
    write(f.temp.path().join("corrected.json"), &draft);
    f.ok([
        "palette",
        "propose",
        "--project",
        f.project_arg(),
        "--file",
        "corrected.json",
    ]);
    let (fresh, _) = prepare(&f);
    success(import(&f, &result(&fresh, vec![second], vec![reason(1)])));
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    let palette = f.work.join("color-bible.json");
    let published = fs::read(&palette).unwrap();
    let locked: Value = support::read(&palette);
    assert_eq!(
        locked["characters"][0]["anchors"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        locked["characters"][0]["anchors"][0]["scope"]["target"]["label"],
        2
    );
    // Keep the published anchor in a current-revision draft to exercise its verified authority.
    f.ok([
        "palette",
        "propose",
        "--project",
        f.project_arg(),
        "--file",
        palette.to_str().unwrap(),
    ]);
    let (fresh, _) = prepare(&f);
    success(import(
        &f,
        &result(&fresh, vec![], vec![reason(1), reason(2)]),
    ));
    assert_eq!(fs::read(palette).unwrap(), published);
}

#[test]
fn final_review_reused_numeric_label_does_not_conflict_with_obsolete_draft_membership() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let old = success(batch(&f, 1, "coat", [1, 1, 2, 2]));
    revise_labels(&f, |x, _| if x < 16 { 2 } else { 1 });
    let (fresh, req) = single_label_packet(&f, 1);
    let region = &req["pages"][0]["regions"][0];
    let old_scope = &old["proposal"]["characters"][0]["anchors"][0]["scope"];
    assert_eq!(region["label"], old_scope["target"]["label"]);
    assert_ne!(region["membership_sha256"], old_scope["membership_sha256"]);
    let item = json!({"page_id":req["pages"][0]["page_id"],"label":region["label"],"reason":"This region changed after mask refinement."});
    success(import(&f, &result(&fresh, vec![], vec![item])));
}

#[test]
fn final_review_oversized_proposal_rolls_back_and_previous_draft_remains_publishable() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    f.ok(["references", "discover", "--project", f.project_arg()]);
    success(batch(&f, 1, "coat", [0, 0, 1, 1]));
    let draft_path = f.work.join("references/palette-proposal.json");
    let mut draft: colorizer_ir::ColorBible = support::read(&draft_path);
    draft.characters[0].distinguishing_features = vec![String::new()];
    let target_len = (16 << 20) - 128;
    let padding = target_len - serde_json::to_vec_pretty(&draft).unwrap().len();
    draft.characters[0].distinguishing_features[0] = "x".repeat(padding);
    write(f.temp.path().join("large.json"), &draft);
    drop(draft);
    f.ok([
        "palette",
        "propose",
        "--project",
        f.project_arg(),
        "--file",
        "large.json",
    ]);
    assert_eq!(fs::metadata(&draft_path).unwrap().len(), target_len as u64);
    let (receipt, req) = single_label_packet(&f, 2);
    let mut a = assignment(&req);
    let unseen = json!({"page_id":a["page_id"],"label":a["label"],"reason":"No match established for this label."});
    success(import(&f, &result(&receipt, vec![], vec![unseen])));
    let before = artifact_hashes(&f);
    a["part"] = json!("scarf");
    a["references"][0]["crop"] = json!([0, 0, 3, 2]);
    let out = import(&f, &result(&receipt, vec![a], vec![]));
    assert!(
        !out.status.success(),
        "unreadable cumulative proposal committed"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["code"],
        "BUDGET_EXHAUSTED"
    );
    assert_eq!(artifact_hashes(&f), before);
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    assert_eq!(f.project().color_bible_rev, Some(1));
}

#[test]
fn a_reviewed_provisional_anchor_keeps_the_confidence_of_its_selected_crop() {
    let f = setup();
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let (other_packet, other_request) = single_label_packet(&f, 2);
    let mut other = assignment(&other_request);
    other["part"] = json!("scarf");
    other["confidence"] = json!(0.375);
    let first = success(import(&f, &result(&other_packet, vec![other], vec![])));
    let unaffected = &first["proposal"]["characters"][0]["anchors"][0];
    let original_mapping = f.work.join(first["mapping_path"].as_str().unwrap());
    let original_bytes = fs::read(&original_mapping).unwrap();
    let mut earlier_coat = None;
    for (provided, expected, crop) in [
        (None, 0.0, [0, 0, 1, 1]),
        (Some(0.875), 0.875, [0, 0, 1, 1]),
        (None, 0.875, [1, 1, 2, 2]),
        (Some(0.25), 0.25, [1, 1, 2, 2]),
        (Some(0.0), 0.0, [1, 1, 2, 2]),
        (Some(0.50), 0.50, [1, 1, 2, 2]),
    ] {
        let (packet, request) = single_label_packet(&f, 1);
        let mut a = assignment(&request);
        if let Some(confidence) = provided {
            a["confidence"] = json!(confidence);
        }
        a["references"][0]["crop"] = json!(crop);
        let staged = success(import(&f, &result(&packet, vec![a], vec![])));
        let mapping_path = f.work.join(staged["mapping_path"].as_str().unwrap());
        let mapping: Value = support::read(&mapping_path);
        let anchors = &staged["proposal"]["characters"][0]["anchors"];
        let anchor = &anchors[0];
        assert_eq!(anchor["reference_crop"], json!(crop));
        assert_eq!(mapping["assignments"][0]["confidence"].as_f64(), provided);
        assert_eq!(anchor["confidence"].as_f64(), Some(expected));
        assert_eq!(anchor["verified"], false);
        assert_eq!(&anchors[1], unaffected);
        assert_eq!(fs::read(&original_mapping).unwrap(), original_bytes);
        if provided == Some(0.875) {
            earlier_coat = Some((mapping_path.clone(), fs::read(&mapping_path).unwrap()));
        }
    }
    let (earlier_path, earlier_bytes) = earlier_coat.unwrap();
    assert_eq!(fs::read(earlier_path).unwrap(), earlier_bytes);

    let (invalid_packet, invalid_request) = single_label_packet(&f, 1);
    let mut invalid = assignment(&invalid_request);
    invalid["confidence"] = json!(1.125);
    let before = artifact_hashes(&f);
    assert!(
        !import(&f, &result(&invalid_packet, vec![invalid], vec![]))
            .status
            .success()
    );
    assert_eq!(artifact_hashes(&f), before);

    let published = f.ok(["palette", "lock", "--project", f.project_arg()]);
    let approved = &published["palette"]["characters"][0]["anchors"][0];
    assert_eq!(approved["confidence"], 0.50);
    assert_eq!(approved["verified"], true);
    assert_eq!(
        published["palette"]["characters"][0]["anchors"][1]["confidence"],
        0.375
    );

    let (packet, request) = single_label_packet(&f, 1);
    let mut a = assignment(&request);
    a["confidence"] = json!(0.125);
    a["references"][0]["crop"] = json!([1, 1, 2, 2]);
    let staged = success(import(&f, &result(&packet, vec![a], vec![])));
    assert_eq!(&staged["proposal"]["characters"][0]["anchors"][0], approved);
}
