mod support;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use colorizer_ir::{MaskSet, Project};
use image::{GrayImage, ImageBuffer, Luma, Rgb, RgbImage};
use serde_json::{Value, json};
use support::{chapter, ok, read, run};

const PROJECT: &str = "Story 色";

fn build_page(cwd: &Path, input: &Path, art: &GrayImage) -> (PathBuf, String, MaskSet) {
    art.save(input.join("page_1.png")).unwrap();
    ok(cwd, ["import", input.to_str().unwrap(), "--out", PROJECT]);
    let work = cwd.join(PROJECT).join("work");
    let project: Project = read(work.join("project.json"));
    let page = project.pages[0].page_id.to_string();
    ok(
        cwd,
        ["masks", "build", "--project", PROJECT, "--page", &page],
    );
    let masks = read(work.join(format!("masks/{page}.json")));
    (work, page, masks)
}

fn revise_args<'a>(page: &'a str, manifest: &'a str) -> [&'a str; 8] {
    [
        "masks",
        "revise",
        "--project",
        PROJECT,
        "--page",
        page,
        "--override",
        manifest,
    ]
}

#[test]
fn masks_revise_accepts_png_planes_on_large_page() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    let (w, h) = (1536, 1024);
    let art = GrayImage::from_fn(w, h, |_, y| Luma([if y == 0 { 0 } else { 240 }]));
    let (work, page, before) = build_page(cwd, &input, &art);
    let edits = cwd.join("mask edits");
    fs::create_dir(&edits).unwrap();
    let p = GrayImage::from_fn(w, h, |x, y| {
        Luma([if (24..48).contains(&x) && (24..40).contains(&y) {
            255
        } else {
            0
        }])
    });
    let e = GrayImage::from_fn(w, h, |x, y| Luma([255 - p.get_pixel(x, y).0[0]]));
    let u = GrayImage::new(w, h);
    let r = GrayImage::from_fn(w, h, |x, y| {
        Luma([if e.get_pixel(x, y).0[0] == 0 {
            0
        } else if x < w / 2 {
            17
        } else {
            23
        }])
    });
    for (name, plane) in [("p", &p), ("e", &e), ("u", &u), ("a", &e), ("r", &r)] {
        plane.save(edits.join(format!("{name}.png"))).unwrap();
    }
    let manifest = serde_json::to_vec(&json!({
        "width": w, "height": h,
        "p_png": "p.png", "e_png": "e.png", "u_png": "u.png",
        "a_png": "a.png", "r_png": "r.png", "allow_false_positive_removal": true,
        "reason": "Replace the automatic proposal with the traced bubble."
    }))
    .unwrap();
    assert!(manifest.len() < 500);
    fs::write(edits.join("override.json"), manifest).unwrap();
    ok(cwd, revise_args(&page, "mask edits/override.json"));

    let after: MaskSet = read(work.join(format!("masks/{page}.json")));
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(
        image::open(work.join(after.p_relpath.as_str()))
            .unwrap()
            .into_luma8(),
        p
    );
    let labels = image::open(work.join(after.r_relpath.as_str()))
        .unwrap()
        .into_luma16();
    assert_eq!(labels.dimensions(), r.dimensions());
    assert!(
        labels
            .pixels()
            .zip(r.pixels())
            .all(|(actual, expected)| actual.0[0] == u16::from(expected.0[0]))
    );

    let output = run(
        cwd,
        ["masks", "build", "--project", PROJECT, "--page", &page],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "CONFLICT", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("confirmed or manual protection"),
        "{error}"
    );
    let project: Project = read(work.join("project.json"));
    assert_eq!(project.pages[0].mask_rev, Some(after.revision));
}

#[test]
fn masks_revise_mixes_png_planes_with_wide_inline_region_ids() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    let (w, h) = (32, 24);
    let art = GrayImage::from_pixel(w, h, Luma([240]));
    let (work, page, before) = build_page(cwd, &input, &art);
    let n = (w * h) as usize;
    GrayImage::from_pixel(w, h, Luma([255]))
        .save(cwd.join("editable.png"))
        .unwrap();
    let base = json!({
        "width": w, "height": h, "p": vec![0; n], "u": vec![0; n],
        "e_png": cwd.join("editable.png"), "a_png": "editable.png"
    });
    let mut inline = base.clone();
    inline["r"] = json!(vec![300; n]);
    for (revision, manifest) in [(before.revision + 1, inline), (before.revision + 2, base)] {
        fs::write(
            cwd.join("override.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        ok(cwd, revise_args(&page, "override.json"));
        let masks: MaskSet = read(work.join(format!("masks/{page}.json")));
        assert_eq!(masks.revision, revision);
        let labels = image::open(work.join(masks.r_relpath.as_str()))
            .unwrap()
            .into_luma16();
        assert_eq!(labels.into_raw(), vec![300; n]);
    }
}

fn snapshot(work: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let artifacts = ["masks", "regions"]
        .into_iter()
        .flat_map(|dir| fs::read_dir(work.join(dir)).unwrap())
        .map(|entry| entry.unwrap().path());
    std::iter::once(work.join("project.json"))
        .chain(artifacts)
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

#[test]
fn reg_mask_duplicates() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    let (w, h) = (32, 24);
    let n = (w * h) as usize;
    let art = GrayImage::from_pixel(w, h, Luma([240]));
    let (work, page, _) = build_page(cwd, &input, &art);
    GrayImage::new(w, h).save(cwd.join("zero.png")).unwrap();
    GrayImage::from_pixel(w, h, Luma([255]))
        .save(cwd.join("editable.png"))
        .unwrap();
    GrayImage::from_pixel(w, h, Luma([17]))
        .save(cwd.join("labels.png"))
        .unwrap();
    let row = json!({
        "label": 17, "bounds": [0, 0, w, h], "required": true,
        "resolved": false, "character_id": null, "state_id": null,
        "swatch_key": null, "srgb": null
    });
    let mut different = row.clone();
    different["required"] = json!(false);
    for mut manifest in [
        json!({"width": w, "height": h, "p": vec![0; n], "u": vec![0; n],
            "e": vec![255; n], "a": vec![255; n], "r": vec![17; n]}),
        json!({"width": w, "height": h, "p_png": "zero.png", "u_png": "zero.png",
            "e_png": "editable.png", "a_png": "editable.png", "r_png": "labels.png"}),
    ] {
        let write = |manifest: &Value| {
            fs::write(
                cwd.join("override.json"),
                serde_json::to_vec(manifest).unwrap(),
            )
            .unwrap();
        };
        manifest["regions"] = json!([row]);
        write(&manifest);
        ok(cwd, revise_args(&page, "override.json"));
        let before = snapshot(&work);
        for rows in [
            json!([row, row]),
            json!([row, different]),
            json!([different, row]),
        ] {
            manifest["regions"] = rows;
            write(&manifest);
            let output = run(cwd, revise_args(&page, "override.json"));
            assert!(!output.status.success(), "duplicate label accepted");
            let error: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(error["code"], "VALIDATION", "{error}");
            assert!(
                error["message"]
                    .as_str()
                    .unwrap()
                    .contains("duplicate region evidence label 17"),
                "{error}"
            );
            assert_eq!(snapshot(&work), before);
        }
    }
}

#[test]
fn masks_revise_png_rejects_dual_spec_wrong_dims_and_non_l8() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    let (w, h) = (32, 24);
    let art = GrayImage::from_pixel(w, h, Luma([240]));
    let (work, page, _) = build_page(cwd, &input, &art);
    let before = snapshot(&work);
    GrayImage::new(w, h).save(cwd.join("zero.png")).unwrap();
    GrayImage::from_pixel(w, h, Luma([255]))
        .save(cwd.join("editable.png"))
        .unwrap();
    GrayImage::new(w - 1, h)
        .save(cwd.join("wrong-size.png"))
        .unwrap();
    RgbImage::from_pixel(w, h, Rgb([0; 3]))
        .save(cwd.join("rgb.png"))
        .unwrap();
    ImageBuffer::from_pixel(w, h, Luma([17_u16]))
        .save(cwd.join("luma16.png"))
        .unwrap();
    let check = |key, value, expected: &str| {
        let mut manifest = json!({
            "width": w, "height": h, "p_png": "zero.png", "u_png": "zero.png",
            "e_png": "editable.png", "a_png": "editable.png"
        });
        manifest[key] = value;
        fs::write(
            cwd.join("override.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let output = run(cwd, revise_args(&page, "override.json"));
        assert!(!output.status.success(), "expected {expected}");
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["code"], "VALIDATION", "{error}");
        assert!(
            error["message"].as_str().unwrap().contains(expected),
            "{error}"
        );
        assert!(
            snapshot(&work) == before,
            "{expected} changed project or mask files"
        );
    };
    check(
        "p",
        json!([0]),
        "plane p cannot specify both inline array and PNG path",
    );
    check(
        "p_png",
        json!("wrong-size.png"),
        "plane p PNG dimensions must be 32x24",
    );
    check(
        "p_png",
        json!("rgb.png"),
        "plane p PNG must be 8-bit grayscale",
    );
    check(
        "r_png",
        json!("luma16.png"),
        "plane r PNG must be 8-bit grayscale",
    );

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("zero.png", cwd.join("linked.png")).unwrap();
        std::os::unix::fs::symlink(".", cwd.join("linked-dir")).unwrap();
        check(
            "p_png",
            json!("linked.png"),
            "plane p PNG path must not contain symlinks",
        );
        check(
            "p_png",
            json!("linked-dir/zero.png"),
            "plane p PNG path must not contain symlinks",
        );
    }
}
