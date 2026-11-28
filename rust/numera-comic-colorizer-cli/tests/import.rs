mod support;

use std::fs;

use colorizer_ir::{PageClassification, Project, Sha256Digest};
use image::{Rgb, RgbImage};
use support::{chapter, ok, read};

#[test]
fn import_persists_explicit_right_to_left_direction() {
    let (temp, chapter) = chapter().unwrap();
    RgbImage::from_pixel(4, 4, Rgb([200, 20, 80]))
        .save(chapter.join("page.png"))
        .unwrap();
    ok(
        temp.path(),
        [
            "import",
            chapter.to_str().unwrap(),
            "--out",
            "story",
            "--reading-direction",
            "rtl",
        ],
    );
    let project: Project = read(temp.path().join("story/work/project.json"));
    assert_eq!(project.reading_direction.as_deref(), Some("right-to-left"));
}

#[test]
fn doctor_returns_structured_offline_status() {
    let dir = tempfile::tempdir().unwrap();
    let result = ok(dir.path(), ["doctor"]);
    assert_eq!(result["ok"], true);
    assert_eq!(result["network"], false);
    assert_eq!(result["schema_version"], 1);
    assert!(result["compute"]["backend"].is_string());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn import_classifies_and_preserves_originals_in_natural_order() {
    let (dir, chapter) = chapter().unwrap();
    for (name, pixel) in [("page_10.png", [200, 35, 70]), ("page_2.png", [190; 3])] {
        RgbImage::from_pixel(16, 16, Rgb(pixel))
            .save(chapter.join(name))
            .unwrap();
    }
    let imported = ok(
        dir.path(),
        [
            "import",
            chapter.to_str().unwrap(),
            "--out",
            "Color work 日本語",
        ],
    );
    let work = dir.path().join("Color work 日本語/work");
    let project: Project = read(work.join("project.json"));
    assert_eq!(imported, serde_json::to_value(&project).unwrap());
    for (i, (name, classification)) in [
        ("page_2.png", PageClassification::Monochrome),
        ("page_10.png", PageClassification::Colored),
    ]
    .into_iter()
    .enumerate()
    {
        let page = &project.pages[i];
        assert_eq!(page.source_order, i);
        assert_eq!(page.display_name, name);
        assert_eq!(page.classification, classification);
        let original = fs::read(chapter.join(name)).unwrap();
        let copied = fs::read(work.join(page.original_relpath.as_str())).unwrap();
        assert_eq!(original, copied);
        assert_eq!(Sha256Digest::from_bytes(&original), page.original_sha256);
        assert_eq!(
            Sha256Digest::from_file(work.join(page.canonical_relpath.as_str())).unwrap(),
            page.canonical_sha256
        );
    }
    assert_eq!(project.pages.len(), 2);
}
