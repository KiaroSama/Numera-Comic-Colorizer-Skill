use crate::{flow::write, support};
use colorizer_ir::{MaskSet, Sha256Digest};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[test]
fn staged_appearances_can_be_approved_individually_after_the_first_lock() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let work = cwd.join("Book/work");
    let catalog = fixture.join("sources.json");
    support::ok(
        cwd,
        [
            "import",
            fixture.join("page.png").to_str().unwrap(),
            "--out",
            "Book",
        ],
    );
    support::ok(cwd, ["masks", "build", "--project", "Book"]);
    fs::copy(fixture.join("sheet.png"), work.join("references/sheet.png")).unwrap();
    let expected: Value = support::read(fixture.join("result.json"));
    let prepare = || {
        support::ok(
            cwd,
            [
                "references",
                "correspondence-prepare",
                "--project",
                "Book",
                "--sources",
                catalog.to_str().unwrap(),
                "--page",
                "p00001",
            ],
        )
    };
    let import = |mut result: Value| {
        let packet = prepare();
        result["request_id"] = packet["request_id"].clone();
        result["request_sha256"] = packet["request_sha256"].clone();
        write(cwd.join("proposal.json"), &result);
        support::ok(
            cwd,
            [
                "references",
                "correspondence-import",
                "--project",
                "Book",
                "--proposal",
                "proposal.json",
            ],
        );
    };
    let mut winter = expected.clone();
    winter["assignments"].as_array_mut().unwrap().truncate(1);
    winter["unresolved"] = json!([
        {"page_id":"p00001","label":2,"reason":"Awaiting review."},
        {"page_id":"p00001","label":3,"reason":"Awaiting review."},
    ]);
    import(winter);
    support::ok(cwd, ["palette", "lock", "--project", "Book"]);
    let first: Value = support::read(work.join("color-bible.json"));
    import(expected);
    let staged = work.join("references/palette-proposal.json");
    let original: Value = support::read(&staged);
    let select = |character: &str, state: &str| {
        support::run(
            cwd,
            [
                "palette",
                "revise",
                "--from-staged",
                "--project",
                "Book",
                "--character",
                character,
                "--state",
                state,
            ],
        )
    };
    let state_snapshot = || {
        [
            "project.json",
            "color-bible.json",
            "references/bank.json",
            "references/correspondence-materials.json",
            "references/palette-proposal.json",
            "masks/p00001.regions.json",
        ]
        .map(|name| Sha256Digest::from_file(work.join(name)).unwrap())
    };

    let initial = state_snapshot();
    assert!(!select("ren", "absent").status.success());
    let strict = support::run(
        cwd,
        [
            "palette",
            "revise",
            "--project",
            "Book",
            "--character",
            "ren",
            "--state",
            "summer",
            "--file",
            staged.to_str().unwrap(),
        ],
    );
    assert!(!strict.status.success());
    assert_eq!(state_snapshot(), initial);

    let restage = |draft: &Value| {
        write(cwd.join("reviewed.json"), draft);
        support::ok(
            cwd,
            [
                "palette",
                "propose",
                "--project",
                "Book",
                "--file",
                "reviewed.json",
            ],
        );
    };
    let mut ambiguous = original.clone();
    let extra = original["characters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["character_id"] == "ren" && row["state_id"] == "summer")
        .unwrap()
        .clone();
    ambiguous["characters"].as_array_mut().unwrap().push(extra);
    restage(&ambiguous);
    let ambiguous_state = state_snapshot();
    let rejected = select("ren", "summer");
    assert!(!rejected.status.success());
    let diagnostic: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("duplicate appearance in staged palette")
    );
    assert_eq!(state_snapshot(), ambiguous_state);

    // A failing assignment after in-memory promotion must retain the entire reviewable draft.
    let mut damaged = original.clone();
    let ren = damaged["characters"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["character_id"] == "ren")
        .unwrap();
    ren["anchors"][0]["scope"]["target"]["bounds"] = json!([1, 1, 1, 1]);
    restage(&damaged);
    let damaged_state = state_snapshot();
    assert!(!select("ren", "summer").status.success());
    assert_eq!(state_snapshot(), damaged_state);
    restage(&original);

    let result = select("ren", "summer");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let locked: Value = support::read(work.join("color-bible.json"));
    assert_eq!(locked["revision"], 2);
    assert_eq!(locked["characters"][0], first["characters"][0]);
    assert_eq!(locked["characters"][1]["character_id"], "ren");
    assert_eq!(locked["characters"].as_array().unwrap().len(), 2);
    let draft: Value = support::read(&staged);
    assert_eq!(draft["revision"], 2);
    assert_eq!(draft["characters"][1], locked["characters"][1]);
    let spring = |p: &Value| {
        p["characters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["state_id"] == "spring")
            .unwrap()
            .clone()
    };
    assert_eq!(spring(&draft), spring(&original));
    let pending: Value = support::read(work.join("references/correspondence-materials.json"));
    assert_eq!(pending["records"].as_array().unwrap().len(), 1);
    assert_eq!(pending["records"][0]["state_id"], "spring");
    assert!(pending["profiles"]["mira:spring:coat"].is_string());
    let published: Value = support::read(work.join("references/bank.json"));
    assert!(
        published["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["state_id"] != "spring")
    );
    let before_retry = state_snapshot();
    assert!(!select("ren", "summer").status.success());
    assert_eq!(state_snapshot(), before_retry);
    let rebased_bytes = fs::read(&staged).unwrap();
    write(&staged, &original);
    let stale_state = state_snapshot();
    assert!(!select("mira", "spring").status.success());
    assert_eq!(state_snapshot(), stale_state);
    fs::write(&staged, rebased_bytes).unwrap();

    let result = select("mira", "spring");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let final_palette: Value = support::read(work.join("color-bible.json"));
    assert_eq!(final_palette["revision"], 3);
    assert_eq!(final_palette["characters"].as_array().unwrap().len(), 3);
    assert_eq!(final_palette["characters"][1], locked["characters"][1]);
    let hints = support::ok(
        cwd,
        ["masks", "hints", "--project", "Book", "--page", "p00001"],
    );
    assert_eq!(hints["palette_rev"], 3);
    let colors: Vec<_> = hints["hints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (&h["region_id"], &h["srgb"]))
        .collect();
    assert_eq!(
        serde_json::to_value(colors).unwrap(),
        json!([[1, [160, 55, 50]], [2, [45, 65, 164]], [3, [50, 154, 60]]])
    );
    let pending: Value = support::read(work.join("references/correspondence-materials.json"));
    assert_eq!(pending["records"], json!([]));
}

#[test]
fn correspondence_example_binds_approved_hints_host_patches_and_native_pixels() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path();
    let work = cwd.join("Book/work");
    let file = |name| fixture.join(name).to_str().unwrap().to_owned();
    support::ok(cwd, ["import", &file("page.png"), "--out", "Book"]);
    support::ok(cwd, ["masks", "build", "--project", "Book"]);
    fs::copy(fixture.join("sheet.png"), work.join("references/sheet.png")).unwrap();
    let packet = support::ok(
        cwd,
        [
            "references",
            "correspondence-prepare",
            "--project",
            "Book",
            "--sources",
            &file("sources.json"),
            "--page",
            "p00001",
        ],
    );
    let request_path = work.join(packet["request_path"].as_str().unwrap());
    let request: Value = support::read(&request_path);
    let sample: Value = support::read(fixture.join("request.json"));
    assert_eq!(request, sample);
    let proposal: Value = support::read(fixture.join("result.json"));
    assert_eq!(packet["request_sha256"], proposal["request_sha256"]);
    let imported = support::ok(
        cwd,
        [
            "references",
            "correspondence-import",
            "--project",
            "Book",
            "--proposal",
            &file("result.json"),
        ],
    );
    assert_eq!(imported["unresolved_count"], 1);
    let palette = support::ok(cwd, ["palette", "lock", "--project", "Book"]);
    let hints = support::ok(
        cwd,
        ["masks", "hints", "--project", "Book", "--page", "p00001"],
    );
    let mut caps: Value = serde_json::from_str(include_str!(
        "../../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    caps["max_references"] = json!(3);
    write(cwd.join("caps.json"), &caps);
    let plan = support::ok(
        cwd,
        [
            "plan",
            "--project",
            "Book",
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ],
    );
    assert_eq!(plan["route"], "source_conditioned_local_mask");
    let jobs = support::ok(
        cwd,
        [
            "jobs",
            "prepare",
            "--project",
            "Book",
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ],
    );
    let job = &jobs[0];
    let page = &request["pages"][0];
    assert_eq!(job["source_sha256"], page["canonical"]["sha256"]);
    assert_eq!(job["palette_rev"], hints["palette_rev"]);
    assert_eq!(job["region_mappings"].as_array().unwrap().len(), 3);
    assert_eq!(job["references"].as_array().unwrap().len(), 3);
    let rendered = support::ok(
        cwd,
        [
            "compose",
            "--project",
            "Book",
            "--mode",
            "region-flat",
            "--device",
            "auto",
        ],
    );
    assert_eq!(rendered[0]["protected_changed_pixels"], 0);
    let qa = support::ok(
        cwd,
        ["qa", "check", "--fail-on-defects", "--project", "Book"],
    );
    assert_eq!(qa[0]["passed"], true, "{qa}");
    let source = image::open(work.join(page["canonical"]["path"].as_str().unwrap()))
        .unwrap()
        .into_rgba8();
    let output = image::open(work.join("rendered/p00001.png"))
        .unwrap()
        .into_rgba8();
    let masks: MaskSet = support::read(work.join("masks/p00001.json"));
    let labels = image::open(work.join(masks.r_relpath.as_str()))
        .unwrap()
        .into_luma16();
    let coverage = image::open(work.join(masks.a_relpath.as_str()))
        .unwrap()
        .into_luma8();
    assert_eq!(source.dimensions(), output.dimensions());
    for assignment in proposal["assignments"].as_array().unwrap() {
        let label = assignment["label"].as_u64().unwrap() as u16;
        let state = palette["palette"]["characters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| {
                s["character_id"] == assignment["character_id"]
                    && s["state_id"] == assignment["state_id"]
            })
            .unwrap();
        let swatch = &state["swatches"][assignment["part"].as_str().unwrap()];
        let hint = hints["hints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["region_id"] == label)
            .unwrap();
        let mapping = job["region_mappings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["target"]["label"] == label)
            .unwrap();
        for field in ["character_id", "state_id"] {
            assert_eq!(hint[field], assignment[field]);
            assert_eq!(mapping[field], assignment[field]);
        }
        for binding in [hint, mapping] {
            assert_eq!(binding["swatch_key"], assignment["part"]);
            assert_eq!(binding["srgb"], swatch["srgb"]);
        }
        assert_eq!(mapping["target"]["labels_sha256"], page["labels"]["sha256"]);
        let patch = &mapping["materials"][0];
        let anchor = &state["anchors"][0];
        assert_eq!(anchor["verified"], true);
        assert_eq!(anchor["reference_id"], patch["ref_id"]);
        assert_eq!(anchor["scope"]["target"], mapping["target"]);
        assert_eq!(mapping["materials"], swatch["materials"]);
        assert_eq!(patch["source_crop"], assignment["references"][0]["crop"]);
        let attachment = job["references"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["ref_id"] == patch["ref_id"])
            .unwrap();
        assert_eq!(attachment["sha256"], patch["patch_sha256"]);
        assert_eq!(
            attachment["sha256"],
            json!(
                Sha256Digest::from_file(work.join(attachment["relpath"].as_str().unwrap()))
                    .unwrap()
            )
        );
        let channel = match (
            assignment["character_id"].as_str(),
            assignment["state_id"].as_str(),
        ) {
            (Some("mira"), Some("winter")) => 0,
            (Some("mira"), Some("spring")) => 1,
            (Some("ren"), Some("summer")) => 2,
            other => panic!("unexpected fixture appearance {other:?}"),
        };
        let mut colored = 0;
        for (x, y, member) in labels.enumerate_pixels() {
            if member[0] == label && coverage.get_pixel(x, y)[0] == 255 {
                let rgb = output.get_pixel(x, y);
                assert!(
                    rgb[channel] > rgb[(channel + 1) % 3] && rgb[channel] > rgb[(channel + 2) % 3]
                );
                colored += 1;
            }
        }
        assert!(colored > 0);
    }
    let mut untouched = 0;
    for (x, y, pixel) in source.enumerate_pixels() {
        let actual = output.get_pixel(x, y);
        assert_eq!(pixel[3], actual[3]);
        if coverage.get_pixel(x, y)[0] == 0 {
            assert_eq!(pixel, actual);
            untouched += 1;
        }
    }
    assert!(untouched > 0);
}

#[test]
fn unresolved_rows_require_a_location_or_complete_appearance() {
    use colorizer_ir::{CorrespondenceRequest, CorrespondenceResult};

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    let request: CorrespondenceRequest = support::read(fixture.join("request.json"));
    let result: Value = support::read(fixture.join("result.json"));
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/correspondence-unresolved.json"
    ))
    .unwrap();
    for case in cases {
        let row = &case["row"];
        let mut proposal = result.clone();
        proposal["unresolved"] = json!([row]);
        // Keep the remaining packet labels accounted for exactly once.
        proposal["assignments"]
            .as_array_mut()
            .unwrap()
            .retain(|a| a["label"] != row["label"]);
        let result: CorrespondenceResult = serde_json::from_value(proposal).unwrap();
        assert_eq!(
            result.validate_against(&request).is_ok(),
            case["valid"].as_bool().unwrap(),
            "{row}"
        );
    }
}
