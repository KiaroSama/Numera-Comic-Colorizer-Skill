#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use colorcore_rs::{linear_to_srgb_u8, srgb_u8_to_linear};
use colorizer_ir::{ColorBible, MaskSet, Project, Sha256Digest};
use flow::{Flow, write};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::json;
use std::fs;
use support::{chapter, ok, read, run};

#[test]
fn region_flat_consumes_a_tiny_reviewed_accent_and_rejects_stale_input() {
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
}
