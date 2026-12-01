#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::{ColorBible, MaskSet, Sha256Digest};
use flow::{Flow, write};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::json;
use std::fs;
use support::{read, run};

#[test]
fn region_flat_consumes_a_tiny_reviewed_accent_and_rejects_stale_input() {
    let f = Flow::new(1);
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
    let request = Sha256Digest::from_bytes(b"fixture projection request");
    let relative = format!("guides/{request}");
    let directory = f.work.join(&relative);
    fs::create_dir_all(&directory).unwrap();
    let candidate = directory.join("candidate.png");
    let support = directory.join("support.png");
    let receipt = directory.join("receipt.json");

    let base = [202, 136, 104];
    let accent = [20, 92, 175];
    let mut image = RgbaImage::from_pixel(width, height, Rgba([base[0], base[1], base[2], 255]));
    for (x, y) in [(15, 11), (16, 11), (15, 12)] {
        image.put_pixel(x, y, Rgba([accent[0], accent[1], accent[2], 255]));
    }
    image.save(&candidate).unwrap();
    let mut valid = GrayImage::from_pixel(width, height, Luma([255]));
    valid.put_pixel(width - 1, height - 1, Luma([0]));
    valid.save(&support).unwrap();
    write(
        &receipt,
        &json!({
            "schema_version":1,"method":"source-chroma-v1","page_id":id,
            "source_sha256":page.canonical_sha256,"mask_sha256":current.mask_sha256,
            "request_sha256":request,"width":width,"height":height,
            "candidate_relpath":format!("{relative}/candidate.png"),
            "support_relpath":format!("{relative}/support.png"),
            "candidate_sha256":Sha256Digest::from_file(&candidate).unwrap(),
            "support_sha256":Sha256Digest::from_file(&support).unwrap()
        }),
    );

    let mut manifest = json!({
        "schema_version":1,"project_id":project.project_id,"page_id":id,
        "source_sha256":page.canonical_sha256,"prior_mask_sha256":current.mask_sha256,
        "palette_sha256":bible.content_sha256,"guide_request_sha256":request,
        "guide_receipt_sha256":Sha256Digest::from_file(&receipt).unwrap(),
        "reviewer":"operator","reason":"Checked guide samples and uncolored pixels",
        "leave_unmatched_uncolored":true,
        "samples":[
            {"region_label":1,"xy":[5,5],"max_rgb_distance":20},
            {"region_label":1,"xy":[15,11],"max_rgb_distance":20}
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

    manifest["prior_mask_sha256"] = json!(current.mask_sha256);
    write(&manifest_path, &manifest);
    let good = fs::read(&candidate).unwrap();
    fs::write(&candidate, b"tampered guide").unwrap();
    assert!(!run(f.temp.path(), args).status.success());
    assert_eq!(snapshots(), before);
    fs::write(&candidate, good).unwrap();

    let result = f.ok(args);
    assert_eq!(result["receipt"]["samples"][1]["pixel_count"], 3);
    assert_eq!(
        result["receipt"]["samples"][1]["output_srgb"],
        json!(accent)
    );
    assert_ne!(
        result["receipt"]["samples"][0]["label"],
        result["receipt"]["samples"][1]["label"]
    );
    let next: MaskSet = read(&mask_path);
    assert_eq!(next.revision, current.revision + 1);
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
    let eye = rendered.get_pixel(15, 11);
    let face = rendered.get_pixel(5, 5);
    assert!(eye[2] > eye[0], "{eye:?}");
    assert!(face[0] > face[2], "{face:?}");
    for (x, y) in [(0, 0), (1, 0), (2, 0), (width - 1, height - 1)] {
        assert_eq!(rendered.get_pixel(x, y), original.get_pixel(x, y));
    }
}
