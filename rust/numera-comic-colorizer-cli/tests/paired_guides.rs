#[path = "support/mask_png_formats.rs"]
mod mask_png_formats;
mod support;
use colorizer_ir::{Project, Sha256Digest};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::{fs, path::Path};
use support::{ok, read, run};

fn file(dir: &Path, name: &str) -> Value {
    json!({"path":name,"sha256":Sha256Digest::from_file(dir.join(name)).unwrap()})
}
const ARGS: [&str; 12] = [
    "guide",
    "project",
    "--project",
    "target",
    "--page",
    "p00001",
    "--donor-project",
    "donor",
    "--donor-page",
    "p00001",
    "--request",
    "request.json",
];

#[test]
fn spread_uses_both_registrations_and_preserves_each_editions_marks() {
    let (scratch, target_input) = support::chapter().unwrap();
    let dir = scratch.path();
    let mut target = RgbaImage::from_pixel(12, 6, Rgba([232, 232, 232, 255]));
    target.put_pixel(2, 2, Rgba([12, 12, 12, 255]));
    let mut donor = RgbaImage::from_pixel(12, 6, Rgba([240, 240, 240, 255]));
    donor.put_pixel(9, 3, Rgba([0, 0, 0, 255]));
    let donor_input = dir.join("input-donor");
    fs::create_dir(&donor_input).unwrap();
    for (name, img, input) in [
        ("target", &target, &target_input),
        ("donor", &donor, &donor_input),
    ] {
        img.save(input.join("page.png")).unwrap();
        ok(dir, ["import", input.to_str().unwrap(), "--out", name]);
    }
    let mut host = RgbaImage::from_fn(12, 6, |x, _| {
        if x == 5 {
            Rgba([210, 100, 100, 255])
        } else {
            Rgba([110, 110, 210, 255])
        }
    });
    host.put_pixel(7, 4, Rgba([245, 243, 245, 255]));
    host.put_pixel(5, 2, Rgba([125, 125, 125, 255]));
    host.save(dir.join("host.png")).unwrap();
    let art = GrayImage::from_fn(12, 6, |x, _| if x == 0 { Luma([0]) } else { Luma([255]) });
    art.save(dir.join("art.png")).unwrap();
    let mut guard = GrayImage::new(12, 6);
    guard.put_pixel(1, 1, Luma([255]));
    guard.save(dir.join("target-guard.png")).unwrap();
    let mut donor_guard = GrayImage::new(12, 6);
    donor_guard.put_pixel(4, 1, Luma([255]));
    donor_guard.save(dir.join("donor-guard.png")).unwrap();
    let project: Project = read(dir.join("target/work/project.json"));
    let donor_project: Project = read(dir.join("donor/work/project.json"));
    let right = [[6, 0], [10, 0], [6, 4]];
    let left = [[0, 0], [4, 0], [0, 4]];
    let dr = [[5, 0], [9, 0], [5, 4]];
    let dl = [[1, 0], [5, 0], [1, 4]];
    let mut request = json!({"schema_version":1,"page_id":"p00001","source_sha256":project.pages[0].canonical_sha256,"donor_page_id":"p00001","donor_source_sha256":donor_project.pages[0].canonical_sha256,"mask_sha256":null,"guide":file(dir,"host.png"),"art":file(dir,"art.png"),"target_guard":file(dir,"target-guard.png"),"donor_guard":file(dir,"donor-guard.png"),"panels":[{"bounds":[0,0,6,6],"target":left,"donor":dl,"guide":dl},{"bounds":[6,0,6,6],"target":right,"donor":dr,"guide":dr}]});
    let req = dir.join("request.json");
    for (field, name) in [
        ("art", "art.png"),
        ("target_guard", "target-guard.png"),
        ("donor_guard", "donor-guard.png"),
    ] {
        let path = dir.join(name);
        let original = fs::read(&path).unwrap();
        for replacement in [
            mask_png_formats::subbyte_gray(&original, 1),
            mask_png_formats::animated(&original),
        ] {
            fs::write(&path, replacement).unwrap();
            request[field] = file(dir, name);
            fs::write(&req, serde_json::to_vec(&request).unwrap()).unwrap();
            assert!(!run(dir, ARGS).status.success(), "{field}");
        }
        fs::write(&path, original).unwrap();
        request[field] = file(dir, name);
    }
    fs::write(&req, serde_json::to_vec(&request).unwrap()).unwrap();
    let receipt = ok(dir, ARGS);
    assert_eq!(ok(dir, ARGS), receipt);
    let path = |key: &str| dir.join("target/work").join(receipt[key].as_str().unwrap());
    let result = image::open(path("candidate_relpath")).unwrap().to_rgba8();
    let support = image::open(path("support_relpath")).unwrap().to_luma8();
    for (x, y) in [(0, 2), (1, 1), (3, 1), (2, 2), (10, 3), (4, 2)] {
        assert_eq!(result.get_pixel(x, y), target.get_pixel(x, y));
        assert_eq!(support[(x, y)][0], 0);
    }
    for x in [4, 6] {
        let p = result[(x, 0)];
        assert!(p[0] > p[2]);
        assert_eq!(p[0], 232);
        assert_eq!(support[(x, 0)][0], 255);
    }
    let pale = result[(8, 4)];
    assert!(pale[1] < pale[0] && pale[0] - pale[1] <= 3);
    let preserved = fs::read(path("candidate_relpath")).unwrap();
    assert_eq!(
        receipt["candidate_sha256"],
        Sha256Digest::from_bytes(&preserved).as_str()
    );
    request["panels"][1]["bounds"] = json!([5, 0, 6, 6]);
    fs::write(&req, serde_json::to_vec(&request).unwrap()).unwrap();
    assert!(!run(dir, ARGS).status.success());
    request["source_sha256"] = request["donor_source_sha256"].clone();
    fs::write(&req, serde_json::to_vec(&request).unwrap()).unwrap();
    assert!(!run(dir, ARGS).status.success());
    assert_eq!(fs::read(path("candidate_relpath")).unwrap(), preserved);
}
