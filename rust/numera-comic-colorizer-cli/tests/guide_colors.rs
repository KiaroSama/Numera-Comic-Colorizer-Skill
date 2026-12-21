#[path = "support/approved_appearance.rs"]
mod approved_appearance;
#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
#[path = "support/mask_png_formats.rs"]
mod mask_png_formats;
mod support;

use approved_appearance::{approve_appearance, saved_files};

use colorcore_rs::{linear_to_srgb_u8, srgb_u8_to_linear};
use colorizer_ir::{ColorBible, MaskSet, Project, Sha256Digest};
use flow::{Flow, write};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::fs;
use support::{chapter, ok, read, run};

#[test]
fn reg_partial_coverage_region_flat_consumes_a_tiny_reviewed_accent_and_rejects_stale_input() {
    let (temp, input) = chapter().unwrap();
    let mut source = RgbaImage::from_pixel(32, 24, Rgba([160, 160, 160, 255]));
    for x in 0..source.width() {
        source.put_pixel(x, 0, Rgba([0, 0, 0, 255]));
    }
    for x in [1, 2] {
        source.put_pixel(x, 0, Rgba([160, 160, 160, 255]));
    }
    let partial = (9, 8);
    source.save(input.join("page_02.png")).unwrap();
    RgbaImage::from_pixel(32, 24, Rgba([226, 51, 115, 255]))
        .save(input.join("page_10.png"))
        .unwrap();
    ok(
        temp.path(),
        ["import", input.to_str().unwrap(), "--out", "Story 色"],
    );
    let f = Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    f.lock_palette(1);
    let project = f.project();
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    let p = f.project_arg();
    f.ok(["masks", "build", "--project", p, "--page", id]);

    let (width, height) = (page.width, page.height);
    let n = (width * height) as usize;
    let mut protected = vec![0_u8; n];
    let mut uncertain = vec![0_u8; n];
    let mut editable = vec![255_u8; n];
    let mut alpha = vec![255_u8; n];
    let mut labels = vec![1_u16; n];
    for (x, plane) in [(1, &mut protected), (2, &mut uncertain)] {
        plane[x] = 255;
        editable[x] = 0;
        alpha[x] = 0;
        labels[x] = 0;
    }
    alpha[(partial.1 * width + partial.0) as usize] = 128;
    write(
        f.temp.path().join("initial.json"),
        &json!({
            "width":width,"height":height,"p":protected,"e":editable,"u":uncertain,
            "a":alpha,"r":labels,"allow_false_positive_removal":true,"reason":"Review native fixture"
        }),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        p,
        "--page",
        id,
        "--override",
        "initial.json",
    ]);
    let mask_path = f.work.join(format!("masks/{id}.json"));
    let current: MaskSet = read(&mask_path);
    let bible: ColorBible = read(f.work.join("color-bible.json"));
    let fixture = f.temp.path();
    let donor_input = fixture.join("donor-input");
    fs::create_dir(&donor_input).unwrap();
    RgbaImage::from_pixel(width, height, Rgba([175, 175, 175, 255]))
        .save(donor_input.join("page.png"))
        .unwrap();
    f.ok([
        "import",
        donor_input.to_str().unwrap(),
        "--out",
        "donor-edition",
    ]);
    let donor: Project = read(fixture.join("donor-edition/work/project.json"));
    let donor_page = &donor.pages[0];

    let mut image = RgbaImage::from_pixel(width, height, Rgba([240, 140, 80, 255]));
    for (x, y) in [(15, 11), (16, 11), (15, 12)] {
        image.put_pixel(x, y, Rgba([50, 100, 235, 255]));
    }
    image.put_pixel(25, 16, Rgba([90, 222, 70, 255]));
    image.save(fixture.join("host.png")).unwrap();
    let mut art = GrayImage::from_pixel(width, height, Luma([255]));
    art.put_pixel(width - 1, height - 1, Luma([0]));
    art.save(fixture.join("art.png")).unwrap();
    GrayImage::new(width, height)
        .save(fixture.join("guard.png"))
        .unwrap();
    let file =
        |name| json!({"path":name,"sha256":Sha256Digest::from_file(fixture.join(name)).unwrap()});
    let landmarks = [[0, 0], [width - 1, 0], [0, height - 1]];
    write(
        fixture.join("projection.json"),
        &json!({
            "schema_version":1,"page_id":id,
            "source_sha256":page.canonical_sha256,"mask_sha256":current.mask_sha256,
            "donor_page_id":donor_page.page_id,"donor_source_sha256":donor_page.canonical_sha256,
            "guide":file("host.png"),"art":file("art.png"),
            "target_guard":file("guard.png"),"donor_guard":file("guard.png"),
            "panels":[{"bounds":[0,0,width,height],"target":landmarks,"donor":landmarks,"guide":landmarks}]
        }),
    );
    let projected = f.ok([
        "guide",
        "project",
        "--project",
        p,
        "--page",
        id,
        "--donor-project",
        "donor-edition",
        "--donor-page",
        donor_page.page_id.as_str(),
        "--request",
        "projection.json",
    ]);
    let request = projected["request_sha256"].as_str().unwrap();
    let directory = f.work.join("guides").join(request);
    let candidate = directory.join("candidate.png");
    let receipt = directory.join("receipt.json");
    let projection_request = directory.join("request.json");
    let projection_bytes = fs::read(&projection_request).unwrap();
    let image = image::open(&candidate).unwrap().into_rgba8();
    let rgb = |xy| {
        let [r, g, b, _] = image[xy].0;
        [r, g, b]
    };
    let base = rgb((5, 5));
    let accent = rgb((15, 11));
    assert!(base[0] > base[2] && accent[2] > accent[0]);
    assert_eq!(rgb(partial), base);
    let partial_base = base.map(|sample| {
        let coverage = 128.0 / 255.0;
        linear_to_srgb_u8(
            srgb_u8_to_linear(160) * (1.0 - coverage) + srgb_u8_to_linear(sample) * coverage,
        )
    });

    let mut manifest = json!({
        "schema_version":1,"project_id":project.project_id,"page_id":id,
        "source_sha256":page.canonical_sha256,"prior_mask_sha256":current.mask_sha256,
        "palette_sha256":bible.content_sha256,"guide_request_sha256":request,
        "guide_receipt_sha256":Sha256Digest::from_file(&receipt).unwrap(),
        "reviewer":"operator","reason":"Checked guide samples and uncolored pixels",
        "leave_unmatched_uncolored":true,
        "samples":[
            {"region_label":1,"xy":[5,5],"max_rgb_distance":20},
            {"region_label":1,"xy":[15,11],"max_rgb_distance":20},
            {"region_label":1,"xy":[25,16],"max_rgb_distance":0,"swatch":{
                "character_id":"character-1","state_id":"default","swatch_key":"cloth.base"
            }}
        ]
    });
    let manifest_path = f.temp.path().join("colors.json");
    let args = [
        "masks",
        "guide-colors",
        "--project",
        p,
        "--page",
        id,
        "--manifest",
        "colors.json",
    ];
    let snapshots = || {
        [
            fs::read(f.work.join("project.json")).unwrap(),
            fs::read(&mask_path).unwrap(),
            fs::read(f.work.join(format!("masks/{id}.regions.json"))).unwrap(),
        ]
    };
    let before = snapshots();
    manifest["prior_mask_sha256"] = json!(Sha256Digest::from_bytes(b"old mask"));
    write(&manifest_path, &manifest);
    assert!(!run(f.temp.path(), args).status.success());
    assert_eq!(snapshots(), before);
    let new_receipt = f.work.join(format!(
        "masks/{id}-{}.guide-colors.json",
        current.revision + 1
    ));
    assert!(!new_receipt.exists());

    manifest["prior_mask_sha256"] = json!(current.mask_sha256);
    let support = directory.join("support.png");
    let original_support = fs::read(&support).unwrap();
    let original_receipt = fs::read(&receipt).unwrap();
    for replacement in [
        mask_png_formats::subbyte_gray(&original_support, 2),
        mask_png_formats::animated(&original_support),
    ] {
        fs::write(&support, replacement).unwrap();
        let mut changed = projected.clone();
        changed["support_sha256"] = json!(Sha256Digest::from_file(&support).unwrap());
        write(&receipt, &changed);
        manifest["guide_receipt_sha256"] = json!(Sha256Digest::from_file(&receipt).unwrap());
        write(&manifest_path, &manifest);
        assert!(!run(f.temp.path(), args).status.success());
        assert_eq!(snapshots(), before);
        assert!(!new_receipt.exists());
    }
    fs::write(&support, original_support).unwrap();
    fs::write(&receipt, original_receipt).unwrap();
    manifest["guide_receipt_sha256"] = json!(Sha256Digest::from_file(&receipt).unwrap());
    write(&manifest_path, &manifest);
    let good = fs::read(&candidate).unwrap();
    fs::write(&candidate, b"tampered guide").unwrap();
    assert!(!run(f.temp.path(), args).status.success());
    assert_eq!(snapshots(), before);
    fs::write(&candidate, good).unwrap();
    fs::write(&projection_request, b"tampered projection request").unwrap();
    assert!(!run(f.temp.path(), args).status.success());
    assert_eq!(snapshots(), before);
    assert!(!new_receipt.exists());
    fs::write(&projection_request, projection_bytes).unwrap();

    let result = f.ok(args);
    assert_eq!(result["receipt"]["samples"][1]["pixel_count"], 3);
    assert_eq!(result["receipt"]["samples"][1]["guide_srgb"], json!(accent));
    assert_eq!(
        result["receipt"]["samples"][2]["output_srgb"],
        json!([252, 255, 255])
    );
    assert_ne!(
        result["receipt"]["samples"][0]["label"],
        result["receipt"]["samples"][1]["label"]
    );
    let next: MaskSet = read(&mask_path);
    assert_eq!(next.revision, current.revision + 1);
    let new_labels = image::open(f.work.join(next.r_relpath.as_str()))
        .unwrap()
        .into_luma16();
    assert_eq!(new_labels[(5, 5)], new_labels[partial]);
    assert_ne!(new_labels[(5, 5)], new_labels[(15, 11)]);
    for (was, now) in [
        (current.p_relpath, next.p_relpath),
        (current.e_relpath, next.e_relpath),
        (current.u_relpath, next.u_relpath),
        (current.a_relpath, next.a_relpath),
    ] {
        let pixels = |rel: &colorizer_ir::RelativeWorkPath| {
            image::open(f.work.join(rel.as_str())).unwrap().into_luma8()
        };
        assert_eq!(pixels(&was), pixels(&now));
    }
    let revised = snapshots();
    assert!(!run(f.temp.path(), args).status.success());
    assert_eq!(snapshots(), revised);

    f.compose();
    let original = image::open(f.work.join(page.canonical_relpath.as_str()))
        .unwrap()
        .into_rgba8();
    let rendered = image::open(f.work.join(format!("rendered/{id}.png")))
        .unwrap()
        .into_rgba8();
    for ((x, y), expected) in [((15, 11), accent), ((5, 5), base), (partial, partial_base)] {
        let pixel = rendered.get_pixel(x, y);
        assert!(
            pixel
                .0
                .into_iter()
                .zip(expected)
                .all(|(got, wanted)| got.abs_diff(wanted) <= 1),
            "expected {expected:?} at {x},{y}, got {pixel:?}"
        );
    }
    for (x, y) in [(0, 0), (1, 0), (2, 0), (width - 1, height - 1)] {
        assert_eq!(rendered.get_pixel(x, y), original.get_pixel(x, y));
    }
    let qa = f.ok(["qa", "check", "--project", p, "--page", id]);
    assert_eq!(qa[0]["passed"], true, "{qa}");
}

fn project_reviewed_fixture_guide(f: &Flow) -> (Value, Value) {
    let project = f.project();
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    let (width, height) = (page.width, page.height);
    let current: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let directory = f.temp.path();
    let book = f.project_arg();
    RgbaImage::from_pixel(width, height, Rgba([240, 140, 80, 255]))
        .save(directory.join("guide.png"))
        .unwrap();
    GrayImage::from_pixel(width, height, Luma([255]))
        .save(directory.join("art.png"))
        .unwrap();
    GrayImage::new(width, height)
        .save(directory.join("guard.png"))
        .unwrap();
    let binding = |name: &str| json!({"path": name, "sha256": Sha256Digest::from_file(directory.join(name)).unwrap()});
    let landmarks = [[0, 0], [width - 1, 0], [0, height - 1]];
    let request = json!({
        "schema_version": 1,
        "page_id": id,
        "source_sha256": page.canonical_sha256,
        "mask_sha256": current.mask_sha256,
        "donor_page_id": id,
        "donor_source_sha256": page.canonical_sha256,
        "guide": binding("guide.png"),
        "art": binding("art.png"),
        "target_guard": binding("guard.png"),
        "donor_guard": binding("guard.png"),
        "panels": [{
            "bounds": [0, 0, width, height],
            "target": landmarks, "donor": landmarks, "guide": landmarks
        }]
    });
    let request_path = directory.join("projection.json");
    fs::write(&request_path, serde_json::to_vec(&request).unwrap()).unwrap();
    let projection_args = [
        "guide",
        "project",
        "--project",
        book,
        "--page",
        id,
        "--donor-project",
        book,
        "--donor-page",
        id,
        "--request",
        "projection.json",
    ];
    let projected = f.ok(projection_args);
    (request, projected)
}

#[test]
fn guide_projection_respects_the_buffer_budget_and_keeps_exact_png_bytes() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let (mut request, projected) = project_reviewed_fixture_guide(&f);
    assert!(projected["colored_pixels"].as_u64().unwrap() > 0);
    for output in ["candidate", "support"] {
        let relative = projected[format!("{output}_relpath")].as_str().unwrap();
        let original = fs::read(f.work.join(relative)).unwrap();
        let mut legacy = std::io::Cursor::new(Vec::new());
        image::load_from_memory(&original)
            .unwrap()
            .write_to(&mut legacy, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(legacy.into_inner(), original);
    }
    let directory = f.temp.path();
    let output_dir = f.work.join("guides");
    let artifacts = || fs::read_dir(&output_dir).unwrap().count();
    let prior = artifacts();
    let project = fs::read(f.work.join("project.json")).unwrap();
    let large = directory.join("large.png");
    RgbaImage::from_pixel(768, 768, Rgba([240, 140, 80, 255]))
        .save(&large)
        .unwrap();
    request["guide"] =
        json!({"path": "large.png", "sha256": Sha256Digest::from_file(large).unwrap()});
    let id = request["page_id"].as_str().unwrap();
    write(directory.join("projection.json"), &request);
    for limit in ["0", "1", "18446744073709551615"] {
        let result = run(
            directory,
            [
                "guide",
                "project",
                "--project",
                f.project_arg(),
                "--page",
                id,
                "--donor-project",
                f.project_arg(),
                "--donor-page",
                id,
                "--request",
                "projection.json",
                "--budget-mib",
                limit,
            ],
        );
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stdout).contains("BUDGET_EXHAUSTED"));
        assert_eq!(artifacts(), prior);
        assert_eq!(fs::read(f.work.join("project.json")).unwrap(), project);
    }
}

fn reviewed_guide_manifest(f: &Flow, receipt: &Value, original_receipt: &[u8]) -> Value {
    let project = f.project();
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    let width = page.width;
    let current: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let bible: ColorBible = read(f.work.join("color-bible.json"));
    let support = image::open(f.work.join(receipt["support_relpath"].as_str().unwrap()))
        .unwrap()
        .into_luma8();
    let index = support
        .as_raw()
        .iter()
        .position(|&value| value != 0)
        .unwrap();
    let labels = image::open(f.work.join(current.r_relpath.as_str()))
        .unwrap()
        .into_luma16();
    json!({
        "schema_version": 1,
        "project_id": project.project_id,
        "page_id": id,
        "source_sha256": page.canonical_sha256,
        "prior_mask_sha256": current.mask_sha256,
        "palette_sha256": bible.content_sha256,
        "guide_request_sha256": receipt["request_sha256"],
        "guide_receipt_sha256": Sha256Digest::from_bytes(original_receipt),
        "reviewer": "fixture-reviewer",
        "reason": "Inspected the projected native color and source artwork.",
        "samples": [{
            "region_label": labels.as_raw()[index],
            "xy": [(index % width as usize) as u32, (index / width as usize) as u32],
            "max_rgb_distance": 0,
            "swatch": {
                "character_id": "character-1", "state_id": "default", "swatch_key": "cloth.base"
            }
        }]
    })
}

#[test]
fn guide_colors_reject_mixed_projection_receipt_bindings_before_revision() {
    let f = flow::Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let project = f.project();
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    let directory = f.temp.path();
    let book = f.project_arg();
    let (width, height) = (page.width, page.height);
    let mask_path = f.work.join(format!("masks/{id}.json"));
    let current: MaskSet = read(&mask_path);
    let (request, projected) = project_reviewed_fixture_guide(&f);
    let binding = |name: &str| json!({"path": name, "sha256": Sha256Digest::from_file(directory.join(name)).unwrap()});
    let request_path = directory.join("projection.json");
    let projection_args = [
        "guide",
        "project",
        "--project",
        book,
        "--page",
        id,
        "--donor-project",
        book,
        "--donor-page",
        id,
        "--request",
        "projection.json",
    ];
    let receipt_path = f.work.join(format!(
        "guides/{}/receipt.json",
        projected["request_sha256"].as_str().unwrap()
    ));
    let original_receipt = fs::read(&receipt_path).unwrap();
    let receipt: Value = serde_json::from_slice(&original_receipt).unwrap();

    // Produce another valid projection so every mixed field has real, verified provenance.
    RgbaImage::from_pixel(width, height, Rgba([80, 140, 240, 255]))
        .save(directory.join("second-guide.png"))
        .unwrap();
    let mut second_art = GrayImage::from_pixel(width, height, Luma([255]));
    second_art.put_pixel(width - 1, height - 1, Luma([0]));
    second_art.save(directory.join("second-art.png")).unwrap();
    let mut second_guard = GrayImage::new(width, height);
    second_guard.put_pixel(2, 1, Luma([255]));
    second_guard
        .save(directory.join("second-target-guard.png"))
        .unwrap();
    second_guard.put_pixel(3, 1, Luma([255]));
    second_guard
        .save(directory.join("second-donor-guard.png"))
        .unwrap();
    let mut second_request = request.clone();
    for (field, name) in [
        ("guide", "second-guide.png"),
        ("art", "second-art.png"),
        ("target_guard", "second-target-guard.png"),
        ("donor_guard", "second-donor-guard.png"),
    ] {
        second_request[field] = binding(name);
    }
    let half = width / 2;
    second_request["panels"] = json!(
        [(0, half), (half, width - half)]
            .into_iter()
            .map(|(left, panel_width)| {
                let points = [[left, 0], [left + panel_width - 1, 0], [left, height - 1]];
                json!({
                    "bounds": [left, 0, panel_width, height],
                    "target": points, "donor": points, "guide": points
                })
            })
            .collect::<Vec<_>>()
    );
    fs::write(&request_path, serde_json::to_vec(&second_request).unwrap()).unwrap();
    let second_receipt = f.ok(projection_args);

    let mut colors = reviewed_guide_manifest(&f, &receipt, &original_receipt);
    let colors_path = directory.join("colors.json");
    let args = [
        "masks",
        "guide-colors",
        "--project",
        book,
        "--page",
        id,
        "--manifest",
        "colors.json",
    ];
    let snapshot = || {
        let mut masks = fs::read_dir(f.work.join("masks"))
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    fs::read(path).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        masks.sort_by(|left, right| left.0.cmp(&right.0));
        (
            fs::read(f.work.join("project.json")).unwrap(),
            fs::read(f.work.join(format!("regions/{id}.json"))).unwrap(),
            masks,
        )
    };
    let accepted = snapshot();
    let mut bad_receipts = [
        "guide_sha256",
        "art_sha256",
        "target_guard_sha256",
        "donor_guard_sha256",
        "registered_panels",
    ]
    .into_iter()
    .map(|field| {
        let mut mixed = receipt.clone();
        mixed[field] = second_receipt[field].clone();
        assert_ne!(
            mixed[field], receipt[field],
            "the fixture must change {field}"
        );
        (field, mixed)
    })
    .collect::<Vec<_>>();
    let mut absent_count = receipt.clone();
    absent_count
        .as_object_mut()
        .unwrap()
        .remove("registered_panels");
    bad_receipts.push(("missing registered_panels", absent_count));
    let mut null_count = receipt.clone();
    null_count["registered_panels"] = Value::Null;
    bad_receipts.push(("null registered_panels", null_count));
    for (case, invalid_receipt) in bad_receipts {
        let mixed_bytes = serde_json::to_vec(&invalid_receipt).unwrap();
        fs::write(&receipt_path, &mixed_bytes).unwrap();
        colors["guide_receipt_sha256"] = json!(Sha256Digest::from_bytes(&mixed_bytes));
        fs::write(&colors_path, serde_json::to_vec(&colors).unwrap()).unwrap();
        let output = run(directory, args);
        assert!(
            !output.status.success(),
            "guide colors accepted {case} despite the archived request"
        );
        assert_eq!(
            snapshot(),
            accepted,
            "rejection must preserve accepted state for {case}"
        );
        assert_eq!(fs::read(&receipt_path).unwrap(), mixed_bytes);
    }

    let mut absent_panels = request.clone();
    absent_panels.as_object_mut().unwrap().remove("panels");
    let mut bad_requests = vec![("missing panels", absent_panels, 1)];
    for (case, panels, count) in [
        ("null panels", Value::Null, 1),
        ("non-array panels", json!({}), 1),
        ("empty panels", json!([]), 0),
        (
            "too many panels",
            json!(vec![request["panels"][0].clone(); 257]),
            257,
        ),
    ] {
        let mut invalid_request = request.clone();
        invalid_request["panels"] = panels;
        bad_requests.push((case, invalid_request, count));
    }
    let candidate_bytes =
        fs::read(f.work.join(receipt["candidate_relpath"].as_str().unwrap())).unwrap();
    let support_bytes =
        fs::read(f.work.join(receipt["support_relpath"].as_str().unwrap())).unwrap();
    for (case, invalid_request, count) in bad_requests {
        let raw = serde_json::to_vec(&invalid_request).unwrap();
        let request_sha256 = Sha256Digest::from_bytes(&raw);
        let prefix = format!("guides/{request_sha256}");
        let archive = f.work.join(&prefix);
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("request.json"), &raw).unwrap();
        fs::write(archive.join("candidate.png"), &candidate_bytes).unwrap();
        fs::write(archive.join("support.png"), &support_bytes).unwrap();
        let mut matching_receipt = receipt.clone();
        matching_receipt["request_sha256"] = json!(request_sha256);
        matching_receipt["candidate_relpath"] = json!(format!("{prefix}/candidate.png"));
        matching_receipt["support_relpath"] = json!(format!("{prefix}/support.png"));
        matching_receipt["registered_panels"] = json!(count);
        let receipt_bytes = serde_json::to_vec(&matching_receipt).unwrap();
        fs::write(archive.join("receipt.json"), &receipt_bytes).unwrap();
        let mut request_colors = colors.clone();
        request_colors["guide_request_sha256"] = json!(request_sha256);
        request_colors["guide_receipt_sha256"] = json!(Sha256Digest::from_bytes(&receipt_bytes));
        fs::write(&colors_path, serde_json::to_vec(&request_colors).unwrap()).unwrap();
        assert!(
            !run(directory, args).status.success(),
            "guide colors accepted {case} with consistent archive paths and file digests"
        );
        assert_eq!(
            snapshot(),
            accepted,
            "rejection must preserve accepted state for {case}"
        );
    }

    fs::write(&receipt_path, &original_receipt).unwrap();
    colors["guide_receipt_sha256"] = json!(Sha256Digest::from_bytes(&original_receipt));
    fs::write(&colors_path, serde_json::to_vec(&colors).unwrap()).unwrap();
    let result = f.ok(args);
    assert_eq!(result["masks"]["revision"], current.revision + 1);
}

#[test]
fn managed_guide_colors_require_the_exact_named_appearance() {
    for state in ["default", "summer"] {
        let f = Flow::new(1);
        let approval = approve_appearance(&f, state);
        f.lock_palette(1);
        f.build_masks(1);
        let (_, projected) = project_reviewed_fixture_guide(&f);
        let receipt_path = f.work.join(format!(
            "guides/{}/receipt.json",
            projected["request_sha256"].as_str().unwrap()
        ));
        let original_receipt = fs::read(&receipt_path).unwrap();
        let receipt: Value = serde_json::from_slice(&original_receipt).unwrap();
        let mut manifest = reviewed_guide_manifest(&f, &receipt, &original_receipt);
        manifest["cast_approval_sha256"] = json!(approval);
        write(f.temp.path().join("colors.json"), &manifest);

        let project = f.project();
        let page = &project.pages[0];
        let id = page.page_id.as_str();
        let masks = f.work.join("masks");
        let before = saved_files(&masks);
        let regions = f.work.join(format!("regions/{id}.json"));
        let region_bytes = fs::read(&regions).unwrap();
        let registry = f.work.join("references/cast/registry.json");
        let registry_bytes = fs::read(&registry).unwrap();
        let args = [
            "masks",
            "guide-colors",
            "--project",
            f.project_arg(),
            "--page",
            id,
            "--manifest",
            "colors.json",
        ];
        if state == "default" {
            let result = f.ok(args);
            assert_eq!(result["masks"]["revision"], page.mask_rev.unwrap() + 1);
            assert_eq!(
                result["receipt"]["samples"][0]["output_srgb"],
                json!([252, 255, 255])
            );
            assert!(
                result["receipt"]["samples"][0]["pixel_count"]
                    .as_u64()
                    .unwrap()
                    > 0
            );
        } else {
            let result = run(f.temp.path(), args);
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                !result.status.success() && stdout.contains("character-1:default"),
                "unapproved named guide swatch must be refused: {stdout}"
            );
            assert_eq!(f.project(), project);
            assert_eq!(saved_files(&masks), before);
            assert_eq!(fs::read(&regions).unwrap(), region_bytes);
        }
        assert_eq!(fs::read(&registry).unwrap(), registry_bytes);
        assert_eq!(fs::read(&receipt_path).unwrap(), original_receipt);
    }
}
