#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_ir::Sha256Digest;
use flow::{Flow, write};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::{fs, process::Output};

fn setup() -> Flow {
    let flow = Flow::new(1);
    flow.ok(["masks", "build", "--project", flow.project_arg()]);
    let source = flow.work.join("references/coat.png");
    RgbaImage::from_pixel(4, 4, Rgba([20, 45, 190, 255]))
        .save(&source)
        .unwrap();
    write(
        flow.temp.path().join("catalog.json"),
        &json!({
            "schema_version":1, "sources":[{"reference_id":"coat-sheet","character_id":"hero",
            "state_id":"winter","path":"references/coat.png","sha256":Sha256Digest::from_file(source).unwrap()}]
        }),
    );
    flow
}

fn prepare(f: &Flow) -> (Value, Value) {
    let packet = f.ok([
        "references",
        "correspondence-prepare",
        "--project",
        f.project_arg(),
        "--page",
        f.project().pages[0].page_id.as_str(),
        "--sources",
        "catalog.json",
    ]);
    let path = f.work.join(packet["request_path"].as_str().unwrap());
    assert_eq!(
        packet["request_sha256"],
        json!(Sha256Digest::from_file(&path).unwrap())
    );
    (packet, support::read(path))
}

fn assignment(request: &Value) -> Value {
    let page = &request["pages"][0];
    let region = &page["regions"][0];
    json!({"decision":"proposed","page_id":page["page_id"],"label":region["label"],
        "character_id":"hero","state_id":"winter","part":"coat",
        "references":[{"reference_id":"coat-sheet","crop":[1,1,2,2]}],
        "page_point":region["interior"],"reason":"Coat seam and collar match the winter sheet."})
}

fn result(packet: &Value, assignments: Vec<Value>, unresolved: Vec<Value>) -> Value {
    json!({"schema_version":1,"request_id":packet["request_id"],"request_sha256":packet["request_sha256"],
        "assignments":assignments,"unresolved":unresolved})
}

fn import(f: &Flow, proposal: &Value) -> Output {
    write(f.temp.path().join("result.json"), proposal);
    support::run(
        f.temp.path(),
        [
            "references",
            "correspondence-import",
            "--project",
            f.project_arg(),
            "--proposal",
            "result.json",
        ],
    )
}

#[test]
fn correspondence_prepares_from_images_without_targets() {
    let f = setup();
    let (packet, request) = prepare(&f);
    let page = &request["pages"][0];
    let region = &page["regions"][0];
    assert_eq!(request["references"][0]["dimensions"], json!([4, 4]));
    assert_eq!(page["dimensions"], json!([32, 24]));
    assert!(region["membership_sha256"].is_string());
    let overlay = f
        .work
        .join(packet["request_path"].as_str().unwrap())
        .with_file_name(page["overlay"]["path"].as_str().unwrap());
    assert_eq!(image::image_dimensions(overlay).unwrap(), (32, 24));
    let out = import(&f, &result(&packet, vec![assignment(&request)], vec![]));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let proposal: Value = support::read(f.work.join("references/palette-proposal.json"));
    assert_eq!(
        proposal["characters"][0]["swatches"]["coat"]["srgb"],
        json!([20, 45, 190])
    );
    assert_eq!(
        proposal["characters"][0]["swatches"]["coat"]["status"],
        "provisional"
    );
    assert_eq!(proposal["characters"][0]["anchors"][0]["verified"], false);
    assert!(f.project().color_bible_rev.is_none());
}

#[test]
fn correspondence_rejects_stale_region_identity_atomically() {
    let f = setup();
    let (packet, request) = prepare(&f);
    let proposed = result(&packet, vec![assignment(&request)], vec![]);
    let page = &request["pages"][0];
    let labels = f.work.join(page["labels"]["path"].as_str().unwrap());
    let mut raster = image::open(&labels).unwrap().into_luma16();
    let point = &page["regions"][0]["interior"];
    raster.put_pixel(
        point[0].as_u64().unwrap() as u32,
        point[1].as_u64().unwrap() as u32,
        image::Luma([0]),
    );
    raster.save(labels).unwrap();
    let out = import(&f, &proposed);
    assert!(!out.status.success());
    assert!(!f.work.join("references/palette-proposal.json").exists());
    assert!(!f.work.join("references/bank.json").exists());
    assert!(
        !f.work
            .join(packet["request_path"].as_str().unwrap())
            .with_file_name("mapping.json")
            .exists()
    );
}

#[test]
fn correspondence_keeps_ambiguity_unresolved() {
    let f = setup();
    let (packet, request) = prepare(&f);
    let unresolved = json!({"page_id":request["pages"][0]["page_id"],"label":request["pages"][0]["regions"][0]["label"],
        "reason":"Two lookalikes overlap. The eye is smaller than this mixed region."});
    let proposal = result(&packet, vec![], vec![unresolved.clone()]);
    let out = import(&f, &proposal);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let report: Value = support::read(
        f.work
            .join(packet["request_path"].as_str().unwrap())
            .with_file_name("mapping.json"),
    );
    assert_eq!(report["unresolved"][0], unresolved);
    assert!(!f.work.join("references/palette-proposal.json").exists());
    assert!(!f.work.join("references/bank.json").exists());
    assert!(
        fs::read_dir(f.work.join("rendered"))
            .unwrap()
            .next()
            .is_none()
    );
}

fn revise_labels(f: &Flow, label: impl Fn(u32, u32) -> u16) {
    let page = &f.project().pages[0];
    let masks: colorizer_ir::MaskSet =
        support::read(f.work.join(format!("masks/{}.json", page.page_id)));
    let plane = |p: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(p.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let e = plane(&masks.e_relpath);
    let r: Vec<_> = e
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            if v == 0 {
                0
            } else {
                label(i as u32 % page.width, i as u32 / page.width)
            }
        })
        .collect();
    write(
        f.temp.path().join("labels.json"),
        &json!({"width":page.width,"height":page.height,
        "p":plane(&masks.p_relpath),"u":plane(&masks.u_relpath),"a":plane(&masks.a_relpath),"e":e,"r":r}),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page.page_id.as_str(),
        "--override",
        "labels.json",
    ]);
}

#[test]
fn independent_stale_dependencies_preserve_existing_artifacts() {
    let f = setup();
    f.lock_palette(1);
    let (packet, req) = prepare(&f);
    let proposed = result(&packet, vec![assignment(&req)], vec![]);
    let request = f.work.join(packet["request_path"].as_str().unwrap());
    let page = &req["pages"][0];
    let id = f.project().pages[0].page_id.clone();
    let label = page["regions"][0]["label"].clone();
    let unresolved = json!({"page_id":id,"label":label,"reason":"The coat is occluded."});
    assert!(
        import(&f, &result(&packet, vec![], vec![unresolved]))
            .status
            .success()
    );
    let report = request.with_file_name("mapping.json");
    let saved_report = fs::read(&report).unwrap();
    let bank = f.work.join("references/bank.json");
    let saved_bank = fs::read(&bank).unwrap();
    let proposal_path = f.work.join("references/palette-proposal.json");
    let saved_proposal = fs::read(&proposal_path).unwrap();
    let old_palette = fs::read(f.work.join("color-bible.json")).unwrap();
    for dependency in [
        request.clone(),
        f.work.join("references/coat.png"),
        f.work.join(page["canonical"]["path"].as_str().unwrap()),
        f.work.join(page["labels"]["path"].as_str().unwrap()),
        request.with_file_name(page["overlay"]["path"].as_str().unwrap()),
        request.with_file_name(req["references"][0]["oriented"]["path"].as_str().unwrap()),
        request.with_file_name(
            page["regions"][0]["detail"]["asset"]["path"]
                .as_str()
                .unwrap(),
        ),
        f.work.join(format!("masks/{id}.regions.json")),
        f.work.join("color-bible.json"),
        proposal_path.clone(),
    ] {
        let original = fs::read(&dependency).unwrap();
        let mut altered = original.clone();
        altered.push(b' ');
        fs::write(&dependency, altered).unwrap();
        let failure = import(&f, &proposed);
        assert!(
            !failure.status.success(),
            "accepted altered {}",
            dependency.display()
        );
        fs::write(&dependency, original).unwrap();
        assert_eq!(fs::read(&report).unwrap(), saved_report);
        assert_eq!(fs::read(&bank).unwrap(), saved_bank);
        assert_eq!(fs::read(&proposal_path).unwrap(), saved_proposal);
    }
    // This is a valid new mask rather than corrupt data. Numeric label 1 survives the revision.
    revise_labels(&f, |x, _| if x < 16 { 1 } else { 2 });
    let (_, fresh) = prepare(&f);
    assert_eq!(fresh["pages"][0]["regions"][0]["label"], label);
    assert_ne!(
        fresh["pages"][0]["regions"][0]["membership_sha256"],
        page["regions"][0]["membership_sha256"]
    );
    assert!(!import(&f, &proposed).status.success());
    assert_eq!(fs::read(&report).unwrap(), saved_report);
    assert_eq!(
        fs::read(f.work.join("color-bible.json")).unwrap(),
        old_palette
    );
}

#[test]
fn result_rejects_mixed_ownership_foreign_evidence_and_preview_coordinates() {
    let f = setup();
    revise_labels(&f, |x, y| if (x, y) == (16, 14) { 2 } else { 1 });
    let (packet, req) = prepare(&f);
    let region = &req["pages"][0]["regions"][1];
    let unresolved = json!({"page_id":req["pages"][0]["page_id"],"label":region["label"],"reason":"Tiny accent needs reviewed color guidance."});
    let a = assignment(&req);
    let base = result(&packet, vec![a.clone()], vec![unresolved]);
    let mut bad = Vec::new();
    for (key, value) in [
        ("label", json!(0)),
        ("label", json!(32767)),
        ("state_id", json!("summer")),
        (
            "references",
            json!([{"reference_id":"unknown","crop":[0,0,1,1]}]),
        ),
        (
            "references",
            json!([{"reference_id":"coat-sheet","crop":[3,3,2,2]}]),
        ),
        (
            "references",
            json!([{"reference_id":"coat-sheet","crop":[0,0,0,1]}]),
        ),
        ("page_point", region["interior"].clone()),
        ("preview_scale", json!(0.5)),
        ("confidence", json!(1.2)),
    ] {
        let mut result = base.clone();
        result["assignments"][0][key] = value;
        bad.push(result);
    }
    let mut contradictory = base.clone();
    let mut other = a;
    other["part"] = json!("skin");
    contradictory["assignments"]
        .as_array_mut()
        .unwrap()
        .push(other);
    bad.push(contradictory);
    let mut omitted = base.clone();
    omitted["unresolved"] = json!([]);
    bad.push(omitted);
    for invalid in bad {
        assert!(!import(&f, &invalid).status.success(), "{invalid}");
        assert!(!f.work.join("references/palette-proposal.json").exists());
        assert!(!f.work.join("references/bank.json").exists());
    }
    let out = import(&f, &base);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn conflicting_manual_ownership_rolls_back_new_patches_and_mapping_report() {
    let f = setup();
    f.lock_palette(1);
    let id = f.project().pages[0].page_id.clone();
    f.resolve_masks(id.as_str(), "character-1");
    f.compose();
    let (packet, req) = prepare(&f);
    let report = f
        .work
        .join(packet["request_path"].as_str().unwrap())
        .with_file_name("mapping.json");
    let unresolved =
        json!({"page_id":id,"label":1,"reason":"Existing manual assignment takes precedence."});
    assert!(
        import(&f, &result(&packet, vec![], vec![unresolved]))
            .status
            .success()
    );
    let saved = [
        report,
        f.work.join("references/bank.json"),
        f.work.join("references/palette-proposal.json"),
        f.work.join(format!("rendered/{id}.png")),
        f.work.join(format!("masks/{id}.regions.json")),
    ]
    .map(|p| {
        let bytes = fs::read(&p).unwrap();
        (p, bytes)
    });
    let out = import(&f, &result(&packet, vec![assignment(&req)], vec![]));
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("approved color assignment"));
    for (p, bytes) in saved {
        assert_eq!(fs::read(p).unwrap(), bytes);
    }
    assert!(
        !fs::read_dir(f.work.join("references"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("material-"))
    );
}

#[test]
fn oriented_sheet_measurements_use_the_pixels_shown_in_the_packet() {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    let f = setup();
    let source = f.work.join("references/coat.png");
    let mut raw = RgbaImage::from_pixel(3, 2, Rgba([80, 60, 40, 255]));
    raw.put_pixel(0, 1, Rgba([10, 200, 40, 255]));
    let mut encoder = PngEncoder::new(fs::File::create(&source).unwrap());
    // Little-endian TIFF IFD with orientation 6 (rotate 90 degrees clockwise).
    encoder
        .set_exif_metadata(vec![
            73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ])
        .unwrap();
    encoder
        .write_image(raw.as_raw(), 3, 2, ExtendedColorType::Rgba8)
        .unwrap();
    let catalog = f.temp.path().join("catalog.json");
    let mut data: Value = support::read(&catalog);
    data["sources"][0]["sha256"] = json!(Sha256Digest::from_file(source).unwrap());
    write(catalog, &data);
    let (packet, req) = prepare(&f);
    let reference = &req["references"][0];
    assert_eq!(reference["dimensions"], json!([2, 3]));
    let visible = image::open(
        f.work
            .join(packet["request_path"].as_str().unwrap())
            .with_file_name(reference["oriented"]["path"].as_str().unwrap()),
    )
    .unwrap()
    .into_rgba8();
    assert_eq!(visible.get_pixel(0, 0).0, [10, 200, 40, 255]);
    let mut a = assignment(&req);
    a["references"][0]["crop"] = json!([0, 0, 1, 1]);
    let output = import(&f, &result(&packet, vec![a], vec![]));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let proposed: Value = support::read(f.work.join("references/palette-proposal.json"));
    assert_eq!(
        proposed["characters"][0]["swatches"]["coat"]["srgb"],
        json!([10, 200, 40])
    );
}

#[test]
fn batches_account_for_every_label_and_share_one_part_across_disconnected_regions() {
    let f = setup();
    revise_labels(&f, |x, _| 1 + (x / 8) as u16);
    let page = f.project().pages[0].page_id.clone();
    for batch in 1..=2 {
        let receipt = f.ok([
            "references",
            "correspondence-prepare",
            "--project",
            f.project_arg(),
            "--page",
            page.as_str(),
            "--sources",
            "catalog.json",
            "--batch-size",
            "2",
            "--batch",
            &batch.to_string(),
        ]);
        assert_eq!(receipt["batch_count"], 2);
        let req: Value = support::read(f.work.join(receipt["request_path"].as_str().unwrap()));
        let regions = req["pages"][0]["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 2);
        let assignments = regions
            .iter()
            .enumerate()
            .map(|(i, r)| {
                assert_eq!(r["label"], 2 * (batch - 1) + i + 1);
                let mut a = assignment(&req);
                a["label"] = r["label"].clone();
                a["page_point"] = r["interior"].clone();
                a
            })
            .collect();
        let out = import(&f, &result(&receipt, assignments, vec![]));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    let proposed: Value = support::read(f.work.join("references/palette-proposal.json"));
    assert_eq!(
        proposed["characters"][0]["anchors"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        proposed["characters"][0]["swatches"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn invalid_or_oversized_catalogs_leave_no_packet() {
    let f = setup();
    let file = f.temp.path().join("catalog.json");
    let original: Value = support::read(&file);
    let source = original["sources"][0].clone();
    let id = f.project().pages[0].page_id.clone();
    let reject = || {
        let out = support::run(
            f.temp.path(),
            [
                "references",
                "correspondence-prepare",
                "--project",
                f.project_arg(),
                "--sources",
                "catalog.json",
                "--page",
                id.as_str(),
            ],
        );
        assert!(!out.status.success());
        assert!(!f.work.join("references/correspondence").exists());
    };
    for sources in [vec![source.clone(); 2], vec![source.clone(); 65]] {
        write(&file, &json!({"schema_version":1,"sources":sources}));
        reject();
    }
    for (key, value) in [
        ("targets", json!([1])),
        ("path", json!("../coat.png")),
        ("parts", json!([{"part":"coat","crop":[0,0,99,2]}])),
    ] {
        let mut wrong = original.clone();
        wrong["sources"][0][key] = value;
        write(&file, &wrong);
        reject();
    }
    fs::write(&file, vec![b' '; (16 << 20) + 1]).unwrap();
    reject();
}

#[path = "support/correspondence_publication.rs"]
mod publication;
