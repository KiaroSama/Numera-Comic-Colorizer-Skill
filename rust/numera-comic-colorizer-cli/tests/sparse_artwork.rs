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
fn reg_coverage_floor_sparse_subjects_require_reviewed_source_bound_coverage() {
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
    verify_label_only_derivation(&f, &scoped, &e);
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
    let region_path = work.join(format!("masks/{id}.regions.json"));
    let original: Value = read(&region_path);
    for missing in [true, false] {
        let mut evidence = original.clone();
        if missing {
            evidence.as_object_mut().unwrap().remove("findings");
        } else {
            evidence["findings"] = json!([]);
        }
        fs::write(&region_path, serde_json::to_vec(&evidence).unwrap()).unwrap();
        f.compose();
        let qa = f.ok(["qa", "check", "--project", book, "--page", id]);
        assert_eq!(qa[0]["passed"], false, "{qa}");
        assert!(
            qa[0]["hard_gate_failures"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("Editable coverage is below policy"))),
            "{qa}"
        );
    }
}

fn verify_label_only_derivation(f: &flow::Flow, scoped: &MaskSet, e: &[u8]) {
    use colorizer_ir::WorkRoot;
    use colorizer_vision::{MaskBuffers, apply_label_revision};
    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let mut page = f.project().pages[0].clone();
    let buffers = MaskBuffers {
        width: scoped.width,
        height: scoped.height,
        p: e.iter().map(|&v| 255 - v).collect(),
        e: e.to_vec(),
        u: vec![0; e.len()],
        a: e.to_vec(),
        r: e.iter().map(|&v| if v == 0 { 0 } else { 17 }).collect(),
    };
    let mut changed = buffers.clone();
    changed.a[e.iter().position(|&v| v != 0).unwrap()] = 128;
    assert!(apply_label_revision(&mut page, scoped, changed, &root).is_err());
    assert_eq!(page.mask_rev, Some(scoped.revision));
    let source_path = root.resolve(&page.canonical_relpath).unwrap();
    let saved = fs::read(&source_path).unwrap();
    fs::write(&source_path, b"different page").unwrap();
    assert!(apply_label_revision(&mut page, scoped, buffers.clone(), &root).is_err());
    fs::write(source_path, saved).unwrap();
    let (fresh, _, regions) = apply_label_revision(&mut page, scoped, buffers, &root).unwrap();
    assert!(regions.findings.is_empty());
    assert_eq!(regions.regions[0].id, 17);
    let receipt = fresh.reviewed_artwork.as_ref().unwrap();
    let original = scoped.reviewed_artwork.as_ref().unwrap();
    assert_eq!(receipt.review, original.review);
    assert_eq!(
        receipt.carried_from_mask_sha256.as_ref(),
        Some(&scoped.mask_sha256)
    );
    assert_eq!(receipt.considered_pixels, original.considered_pixels);
    let bytes = |m: &MaskSet| fs::read(root.resolve(&m.artwork_path().unwrap()).unwrap()).unwrap();
    assert_eq!(bytes(scoped), bytes(&fresh));
}

#[test]
fn label_only_refinement_keeps_the_reviewed_artwork_coverage() {
    let (temp, input) = support::chapter().unwrap();
    let directory = temp.path();
    let (width, height) = (32, 24);
    let mut source = GrayImage::from_pixel(width, height, Luma([255]));
    let mut subjects = GrayImage::new(width, height);
    for left in [4, 20] {
        for y in 8..14 {
            for x in left..left + 6 {
                source.put_pixel(x, y, Luma([175]));
                subjects.put_pixel(x, y, Luma([255]));
            }
        }
    }
    source.save(input.join("page.png")).unwrap();
    subjects.save(directory.join("subjects.png")).unwrap();
    ok(
        directory,
        ["import", input.to_str().unwrap(), "--out", "story"],
    );
    let work = directory.join("story/work");
    let project: Project = read(work.join("project.json"));
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    ok(
        directory,
        ["masks", "build", "--project", "story", "--page", id],
    );
    let mask_path = work.join(format!("masks/{id}.json"));
    let initial: MaskSet = read(&mask_path);
    let editable = subjects.as_raw();
    let n = editable.len();
    let proposal = json!({
        "width": width,
        "height": height,
        "p": editable.iter().map(|&value| 255 - value).collect::<Vec<_>>(),
        "e": editable,
        "u": vec![0_u8; n],
        "a": editable,
        "r": editable.iter().map(|&value| u16::from(value != 0)).collect::<Vec<_>>(),
        "allow_false_positive_removal": true,
        "reason": "Inspected both illustrated subjects and the surrounding blank paper.",
        "reviewed_artwork": {
            "page_id": id,
            "source_sha256": page.canonical_sha256,
            "prior_mask_sha256": initial.mask_sha256,
            "reviewer": "fixture-reviewer",
            "reason": "Both isolated subjects are fully traced.",
            "mask_png": "subjects.png",
            "mask_sha256": Sha256Digest::from_file(directory.join("subjects.png")).unwrap()
        }
    });
    fs::write(
        directory.join("override.json"),
        serde_json::to_vec(&proposal).unwrap(),
    )
    .unwrap();
    let revised = ok(
        directory,
        [
            "masks",
            "revise",
            "--project",
            "story",
            "--page",
            id,
            "--override",
            "override.json",
        ],
    );
    assert_eq!(revised[0]["regions"]["findings"], json!([]));
    let current: MaskSet = read(&mask_path);
    assert!(current.coverage.editable_ratio < 0.2);
    assert_eq!(
        current.reviewed_artwork.as_ref().unwrap().editable_ratio(),
        1.0
    );

    let refined = ok(
        directory,
        [
            "masks",
            "refine",
            "--project",
            "story",
            "--page",
            id,
            "--radius",
            "1",
        ],
    );
    assert_eq!(refined[0]["changed"], true);
    assert_eq!(
        refined[0]["regions"]["regions"].as_array().unwrap().len(),
        2
    );
    let next: MaskSet = read(&mask_path);
    for (before, after) in [
        (&current.p_relpath, &next.p_relpath),
        (&current.e_relpath, &next.e_relpath),
        (&current.u_relpath, &next.u_relpath),
        (&current.a_relpath, &next.a_relpath),
    ] {
        let pixels = |relative: &colorizer_ir::RelativeWorkPath| {
            image::open(work.join(relative.as_str()))
                .unwrap()
                .into_luma8()
        };
        assert_eq!(pixels(before), pixels(after));
    }
    let inherited = next
        .reviewed_artwork
        .as_ref()
        .expect("a label-only refinement must retain the verified artwork scope");
    assert_eq!(
        inherited.review,
        current.reviewed_artwork.as_ref().unwrap().review
    );
    assert_eq!(
        inherited.carried_from_mask_sha256.as_ref(),
        Some(&current.mask_sha256)
    );
    assert_eq!(refined[0]["regions"]["findings"], json!([]));
}
