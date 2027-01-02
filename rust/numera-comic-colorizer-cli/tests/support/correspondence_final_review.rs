use super::*;

pub(super) fn artifact_hashes(
    f: &Flow,
) -> std::collections::BTreeMap<std::path::PathBuf, Sha256Digest> {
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
