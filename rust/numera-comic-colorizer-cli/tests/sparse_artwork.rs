#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::{MaskSet, Project, Sha256Digest};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::fs;
use support::{chapter, ok, read, run};

#[test]
fn sparse_subjects_require_reviewed_source_bound_coverage() {
    let (temp, input) = chapter().unwrap();
    let f = flow::Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    let dir = f.temp.path();
    let book = f.project_arg();
    let mut source = GrayImage::from_pixel(80, 80, Luma([255]));
    let mut subjects = GrayImage::new(80, 80);
    let mut editable = GrayImage::new(80, 80);
    for (left, top) in [(8, 8), (50, 8), (8, 52), (50, 52)] {
        for (dy, (first, last)) in [
            (3, 6),
            (2, 7),
            (2, 7),
            (2, 7),
            (3, 6),
            (4, 5),
            (2, 7),
            (1, 8),
            (0, 9),
            (0, 9),
        ]
        .into_iter()
        .enumerate()
        {
            for x in first..=last {
                let (x, y) = (left + x, top + dy as u32);
                subjects.put_pixel(x, y, Luma([255]));
                source.put_pixel(x, y, Luma([if dy < 2 { 48 } else { 175 }]));
                if dy >= 2 {
                    editable.put_pixel(x, y, Luma([255]));
                }
            }
        }
    }
    source.save(input.join("page_2.png")).unwrap();
    RgbaImage::from_pixel(32, 24, Rgba([226, 51, 115, 255]))
        .save(input.join("page_10.png"))
        .unwrap();
    let png = dir.join("subjects.png");
    subjects.save(&png).unwrap();
    ok(dir, ["import", input.to_str().unwrap(), "--out", book]);
    f.lock_palette(1);
    let project = f.project();
    let id = project.pages[0].page_id.as_str();
    ok(dir, ["masks", "build", "--project", book, "--page", id]);
    let work = &f.work;
    let project: Project = read(work.join("project.json"));
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    let args = [
        "masks",
        "revise",
        "--project",
        book,
        "--page",
        id,
        "--override",
        "override.json",
    ];
    let manifest = work.join(format!("masks/{id}.json"));
    let current: MaskSet = read(&manifest);
    let e = editable.into_raw();
    let mut proposal = json!({"width":80,"height":80,"p":e.iter().map(|&v|255-v).collect::<Vec<_>>(),"u":vec![0;6400],"e":e,"a":e,"r":e.iter().map(|&v|u16::from(v>0)).collect::<Vec<_>>(),"reason":"Inspected the four printed portraits and the blank paper between them.","allow_false_positive_removal":true});
    let write =
        |v: &Value| fs::write(dir.join("override.json"), serde_json::to_vec(v).unwrap()).unwrap();
    write(&proposal);
    let result = ok(dir, args);
    assert!(
        !result[0]["regions"]["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let plain: MaskSet = read(&manifest);
    let mut regions = result[0]["regions"]["regions"].clone();
    let region = &mut regions.as_array_mut().unwrap()[0];
    region["resolved"] = true.into();
    region["character_id"] = "character-1".into();
    region["state_id"] = "default".into();
    region["swatch_key"] = "cloth.base".into();
    region["srgb"] = json!([252, 255, 255]);
    proposal["regions"] = regions;

    let mut review = json!({"page_id":id,"source_sha256":page.canonical_sha256,"prior_mask_sha256":plain.mask_sha256,"reviewer":"reviewer-a","reason":"Four isolated portraits with blank paper between them.","mask_sha256":Sha256Digest::from_file(&png).unwrap(),"mask_png":"subjects.png"});
    for key in ["source_sha256", "prior_mask_sha256", "mask_sha256"] {
        let mut bad = review.clone();
        bad[key] = json!(current.mask_sha256);
        proposal["reviewed_artwork"] = bad;
        write(&proposal);
        assert!(!run(dir, args).status.success(), "{key}");
        assert_eq!(read::<MaskSet>(&manifest), plain);
    }
    GrayImage::new(80, 80).save(&png).unwrap();
    let mut empty = review.clone();
    empty["mask_sha256"] = json!(Sha256Digest::from_file(&png).unwrap());
    proposal["reviewed_artwork"] = empty;
    write(&proposal);
    assert!(!run(dir, args).status.success());
    subjects.save(&png).unwrap();
    proposal["reviewed_artwork"] = review.clone();
    write(&proposal);
    let revised = ok(dir, args);
    assert_eq!(revised[0]["regions"]["findings"], json!([]));
    let scoped: MaskSet = read(&manifest);
    assert!(scoped.coverage.editable_ratio < 0.2);
    let measurement = scoped.reviewed_artwork.as_ref().unwrap();
    assert_eq!(
        measurement.subject_pixels,
        subjects.as_raw().iter().filter(|&&v| v > 0).count() as u64
    );
    assert_eq!(measurement.considered_pixels, measurement.subject_pixels);
    f.compose();
    let qa = f.ok(["qa", "check", "--project", book, "--page", id]);
    assert_eq!(qa[0]["passed"], true, "{qa}");
    assert_eq!(qa[0]["protected_changed_pixels"], 0);
    let sidecar = work.join(scoped.artwork_path().unwrap().as_str());
    let original = fs::read(&sidecar).unwrap();
    fs::write(&sidecar, b"corrupt").unwrap();
    assert!(
        !run(dir, ["masks", "inspect", "--project", book, "--page", id])
            .status
            .success()
    );
    fs::write(&sidecar, original).unwrap();
    review["prior_mask_sha256"] = json!(scoped.mask_sha256);
    proposal["reviewed_artwork"] = review;
    proposal["a"] = json!(vec![0; 6400]);
    write(&proposal);
    let unpainted = ok(dir, args);
    assert!(
        !unpainted[0]["regions"]["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    proposal.as_object_mut().unwrap().remove("reviewed_artwork");
    proposal["a"] = json!(e);
    write(&proposal);
    let ordinary = ok(dir, args);
    assert!(
        !ordinary[0]["regions"]["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
