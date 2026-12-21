mod support;

use colorizer_ir::{MaskSet, Project, Sha256Digest};
use image::{GrayImage, Luma, Rgb, RgbImage};
use serde_json::{Value, json};
use std::fs;
use support::{chapter, ok, read, run};

#[test]
fn reg_mask_fields() {
    let (temp, input) = chapter().unwrap();
    let dir = temp.path();
    GrayImage::from_pixel(8, 8, Luma([205]))
        .save(input.join("one.png"))
        .unwrap();
    ok(dir, ["import", input.to_str().unwrap(), "--out", "book"]);
    let work = dir.join("book/work");
    let project: Project = read(work.join("project.json"));
    let id = project.pages[0].page_id.as_str();
    ok(dir, ["masks", "build", "--project", "book", "--page", id]);
    let args = [
        "masks",
        "revise",
        "--project",
        "book",
        "--page",
        id,
        "--override",
        "edit.json",
    ];
    let put = |value: &Value| {
        fs::write(dir.join("edit.json"), serde_json::to_vec(value).unwrap()).unwrap()
    };
    let valid = json!({"width":8,"height":8,"p":vec![0u8;64],"u":vec![0u8;64],
        "e":vec![255u8;64],"a":vec![255u8;64],"r":vec![1u16;64]});
    put(&valid);
    ok(dir, args);
    let snapshot = || {
        fs::read_dir(work.join("masks"))
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (path.clone(), fs::read(path).unwrap())
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = snapshot();
    for key in ["reviewed_uncertanty", "reviewed_artwrok"] {
        let mut invalid = valid.clone();
        invalid[key] = json!({});
        put(&invalid);
        let output = run(dir, args);
        assert!(!output.status.success(), "accepted unknown field {key}");
        assert!(String::from_utf8_lossy(&output.stdout).contains(key));
        assert_eq!(snapshot(), before);
    }
}

#[test]
fn restores_only_verified_illustration_from_a_current_uncertainty_mask() {
    let (temp, input) = chapter().unwrap();
    let dir = temp.path();
    GrayImage::from_fn(8, 8, |x, _| Luma([if x == 0 { 0 } else { 205 }]))
        .save(input.join("one.png"))
        .unwrap();
    ok(dir, ["import", input.to_str().unwrap(), "--out", "book"]);
    let work = dir.join("book/work");
    let project: Project = read(work.join("project.json"));
    let id = project.pages[0].page_id.as_str();
    ok(dir, ["masks", "build", "--project", "book", "--page", id]);
    let mask_path = work.join(format!("masks/{id}.json"));
    let args = [
        "masks",
        "revise",
        "--project",
        "book",
        "--page",
        id,
        "--override",
        "edit.json",
    ];
    let put = |value: &Value| {
        fs::write(dir.join("edit.json"), serde_json::to_vec(value).unwrap()).unwrap()
    };
    let mut u = vec![0u8; 64];
    for i in [8, 12, 13] {
        u[i] = 255;
    }
    let mut e: Vec<u8> = u.iter().map(|&v| 255 - v).collect();
    let mut edit = json!({"width":8,"height":8,"p":vec![0u8;64],"e":e,"u":u,"a":e,
        "r": e.iter().map(|&v|u16::from(v>0)).collect::<Vec<_>>(),
        "allow_false_positive_removal":true,"reason":"Inspect the simulated uncertain rectangle."});
    put(&edit);
    ok(dir, args);
    let current: MaskSet = read(&mask_path);

    let art = GrayImage::from_fn(8, 8, |x, y| {
        Luma([if y == 1 && [0, 4].contains(&x) {
            255
        } else {
            0
        }])
    });
    art.save(dir.join("illustration.png")).unwrap();
    GrayImage::from_pixel(8, 8, Luma([255]))
        .save(dir.join("support.png"))
        .unwrap();
    GrayImage::new(8, 8).save(dir.join("keep.png")).unwrap();
    RgbImage::from_pixel(8, 8, Rgb([204, 120, 110]))
        .save(dir.join("guide.png"))
        .unwrap();
    let evidence =
        |name: &str| json!({"png":name,"sha256":Sha256Digest::from_file(dir.join(name)).unwrap()});
    let trace = json!({"source_sha256":current.source_sha256,"mask_sha256":current.mask_sha256,
        "illustration":evidence("illustration.png"),"support":evidence("support.png"),"keep":evidence("keep.png"),
        "guide":evidence("guide.png"),"reviewer":"edition-reviewer","reason":"Confirmed skin within the printed outline."});
    let proposal = |i: usize, base: &Value, reference: &Value, e: &[u8], u: &[u8]| {
        let mut v = base.clone();
        let mut editable = e.to_vec();
        let mut uncertain = u.to_vec();
        editable[i] = 255;
        uncertain[i] = 0;
        v["e"] = json!(editable);
        v["a"] = json!(editable);
        v["u"] = json!(uncertain);
        v["r"] = json!(
            editable
                .iter()
                .map(|&v| u16::from(v > 0))
                .collect::<Vec<_>>()
        );
        v["reviewed_uncertainty"] = reference.clone();
        v
    };
    for bad in [8, 13] {
        put(&proposal(bad, &edit, &trace, &e, &u));
        assert!(!run(dir, args).status.success());
        assert_eq!(read::<MaskSet>(&mask_path).mask_sha256, current.mask_sha256);
    }
    let mut guard = GrayImage::new(8, 8);
    guard.put_pixel(4, 1, Luma([255]));
    guard.save(dir.join("forbidden.png")).unwrap();
    let mut protected = trace.clone();
    protected["keep"] = evidence("forbidden.png");
    put(&proposal(12, &edit, &protected, &e, &u));
    assert!(!run(dir, args).status.success());
    let mut precise = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_pixel(
        8,
        8,
        image::Rgba([51000, 33000, 22000, u16::MAX]),
    );
    precise.put_pixel(4, 1, image::Rgba([51000, 33000, 22000, u16::MAX - 1]));
    precise.save(dir.join("alpha16.png")).unwrap();
    let mut translucent = trace.clone();
    translucent["guide"] = evidence("alpha16.png");
    put(&proposal(12, &edit, &translucent, &e, &u));
    assert!(!run(dir, args).status.success());
    let mut stale = trace.clone();
    stale["mask_sha256"] = json!(Sha256Digest::from_bytes(b"prior"));
    put(&proposal(12, &edit, &stale, &e, &u));
    assert!(!run(dir, args).status.success());
    let mut changed = trace.clone();
    changed["support"]["sha256"] = json!(Sha256Digest::from_bytes(b"wrong"));
    put(&proposal(12, &edit, &changed, &e, &u));
    assert!(!run(dir, args).status.success());
    assert_eq!(read::<MaskSet>(&mask_path).mask_sha256, current.mask_sha256);
    edit = proposal(12, &edit, &trace, &e, &u);
    put(&edit);
    ok(dir, args);
    let after: MaskSet = read(&mask_path);
    assert_eq!(after.revision, current.revision + 1);
    e[12] = 255;
    assert_eq!(
        image::open(work.join(after.e_relpath.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw(),
        e
    );
    let proof: Value = read(work.join(format!(
        "masks/{id}-{}-{}.meta.json",
        after.revision, after.mask_sha256
    )));
    assert!(
        proof["reason"]
            .as_str()
            .unwrap()
            .contains("reviewer=edition-reviewer, samples=1")
    );
    put(&edit);
    assert!(!run(dir, args).status.success());
}
