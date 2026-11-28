#[path = "support/flow.rs"]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{MaskSet, RelativeWorkPath};
use colorizer_vision::MaskBuffers;
use flow::{Flow, write};
use serde_json::{Value, json};
use support::read;

fn load_masks(f: &Flow, page: &str) -> (MaskSet, MaskBuffers) {
    let masks: MaskSet = read(f.work.join(format!("masks/{page}.json")));
    let raster = |path: &RelativeWorkPath| image::open(f.work.join(path.as_str())).unwrap();
    let buffers = MaskBuffers {
        width: masks.width,
        height: masks.height,
        p: raster(&masks.p_relpath).into_luma8().into_raw(),
        e: raster(&masks.e_relpath).into_luma8().into_raw(),
        u: raster(&masks.u_relpath).into_luma8().into_raw(),
        a: raster(&masks.a_relpath).into_luma8().into_raw(),
        r: raster(&masks.r_relpath).into_luma16().into_raw(),
    };
    (masks, buffers)
}

fn revise(f: &Flow, page: &str, buffers: &MaskBuffers) {
    write(
        f.temp.path().join("override.json"),
        &json!({"width": buffers.width, "height": buffers.height, "p": buffers.p,
            "e": buffers.e, "u": buffers.u, "a": buffers.a, "r": buffers.r}),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page,
        "--override",
        "override.json",
    ]);
}

fn add_manual_protection(f: &Flow, page: &str) -> usize {
    let (_, mut buffers) = load_masks(f, page);
    let pixel = buffers.e.iter().rposition(|&e| e != 0).unwrap();
    assert_eq!(buffers.p[pixel], 0);
    buffers.p[pixel] = 255;
    buffers.e[pixel] = 0;
    buffers.a[pixel] = 0;
    buffers.r[pixel] = 0;
    revise(f, page, &buffers);
    pixel
}

#[test]
fn rebuild_refuses_reviewed_manual_protection_after_semantic_edit() {
    let f = Flow::new(1);
    let page_id = f.project().pages[0].page_id.clone();
    let page = page_id.as_str();
    f.lock_palette(1);
    f.build_masks(1);
    let pixel = add_manual_protection(&f, page);
    f.resolve_masks(page, "character-1");
    f.compose();
    f.review();
    assert!(f.project().pages[0].review_rev.is_some());

    let (reviewed, mut buffers) = load_masks(&f, page);
    assert_eq!(buffers.p[pixel], 255);
    assert!(buffers.r.iter().any(|&label| label != 0 && label != 17));
    for label in &mut buffers.r {
        if *label != 0 {
            *label = 17;
        }
    }
    revise(&f, page, &buffers);
    let (before, revised) = load_masks(&f, page);
    assert_eq!(before.revision, reviewed.revision + 1);
    assert_ne!(before.mask_sha256, reviewed.mask_sha256);
    assert_eq!(revised.p, buffers.p);
    assert_eq!(revised.r, buffers.r);
    assert!(f.project().pages[0].review_rev.is_none());

    let paths = [
        f.work.join("project.json"),
        f.work.join(format!("masks/{page}.json")),
        f.work.join(before.p_relpath.as_str()),
        f.work.join(before.r_relpath.as_str()),
    ];
    let snapshots = paths.each_ref().map(|path| fs::read(path).unwrap());
    let output = support::run(
        f.temp.path(),
        [
            "masks",
            "build",
            "--project",
            f.project_arg(),
            "--page",
            page,
        ],
    );
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "CONFLICT", "{error}");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("confirmed or manual protection"),
        "{error}"
    );
    assert!(message.contains("masks revise"), "{error}");
    for (path, original) in paths.into_iter().zip(snapshots) {
        assert_eq!(fs::read(&path).unwrap(), original, "{}", path.display());
    }
    assert_eq!(f.project().pages[0].mask_rev, Some(before.revision));
}

#[test]
fn rebuild_allows_unreviewed_automatic_protection() {
    let f = Flow::new(1);
    let page_id = f.project().pages[0].page_id.clone();
    let args = [
        "masks",
        "build",
        "--project",
        f.project_arg(),
        "--page",
        page_id.as_str(),
    ];
    let first = f.ok(args);
    assert_eq!(first[0]["masks"]["revision"], 1);
    let (masks, _) = load_masks(&f, page_id.as_str());
    assert!(masks.coverage.protected_pixels > 0);
    assert!(f.project().pages[0].review_rev.is_none());
    let rebuilt = f.ok(args);
    assert_eq!(rebuilt[0]["masks"]["revision"], 2);
    assert_eq!(f.project().pages[0].mask_rev, Some(2));
}

#[test]
fn rebuild_all_leaves_earlier_pages_untouched_if_a_later_page_is_protected() {
    let f = Flow::new(2);
    let args = ["masks", "build", "--project", f.project_arg()];
    f.ok(args);
    let project = f.project();
    let first = &project.pages[0].page_id;
    add_manual_protection(&f, project.pages[1].page_id.as_str());

    let mask_path = f.work.join(format!("masks/{first}.json"));
    let project_path = f.work.join("project.json");
    let mask_before = fs::read(&mask_path).unwrap();
    let project_before = fs::read(&project_path).unwrap();
    let output = support::run(f.temp.path(), args);
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], "CONFLICT", "{error}");
    assert_eq!(fs::read(mask_path).unwrap(), mask_before);
    assert_eq!(fs::read(project_path).unwrap(), project_before);
}
