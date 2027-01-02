mod support;

use std::{fs, path::Path};

use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::{PageClassification, Project, Sha256Digest, WorkRoot};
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
fn first_published_import_keeps_mixed_pages_editable_after_retry() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    RgbImage::from_fn(64, 64, |x, _| {
        if x < 16 {
            Rgb([255, 0, 0])
        } else {
            Rgb([127; 3])
        }
    })
    .save(input.join("1.png"))
    .unwrap();
    RgbImage::from_pixel(64, 64, Rgb([130, 124, 124]))
        .save(input.join("2.png"))
        .unwrap();
    RgbImage::from_fn(64, 64, |x, y| {
        if x < 32 {
            Rgb([210, 40, 60])
        } else {
            let binary = if (x / 4 + y / 4).is_multiple_of(2) {
                0
            } else {
                255
            };
            Rgb([binary; 3])
        }
    })
    .save(input.join("3.png"))
    .unwrap();
    let source = input.to_str().unwrap();
    let normal = ok(cwd, ["import", source, "--out", "Complete"]);

    // Stop at the library's first commit and recreate the state before cleanup.
    let root = WorkRoot::create(cwd.join("Book")).unwrap();
    let first = import_project(
        &InputSpec::Folder(input.clone()),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    assert_eq!(first.pages[0].classification, PageClassification::Mixed);
    assert_eq!(first.pages[0].color_pixel_ratio, 0.25);
    assert_eq!(
        first.pages[1].classification,
        PageClassification::Monochrome
    );
    assert_eq!(first.pages[1].color_pixel_ratio, 0.0);
    assert_eq!(first.pages[2].classification, PageClassification::Mixed);
    assert_eq!(first.pages[2].color_pixel_ratio, 0.5);
    assert_eq!(normal["pages"], serde_json::to_value(&first.pages).unwrap());
    assert_eq!(normal["revision"], first.revision);
    let work = root.path();
    let marker = work.join(".import.state.json");
    fs::write(&marker, br#"{"version":1,"stage":".import.stage"}"#).unwrap();
    let stage = work.join(".import.stage");
    fs::create_dir_all(stage.join("source")).unwrap();
    let page = first.pages[0].canonical_relpath.as_str();
    fs::hard_link(work.join(page), stage.join(page)).unwrap();
    let retry = support::run(cwd, ["import", source, "--out", "Book"]);
    assert!(!retry.status.success());
    let error: serde_json::Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(error["code"], "CONFLICT");
    assert!(!marker.exists() && !stage.exists());
    let resumed = ok(cwd, ["resume", "--project", "Book"]);
    assert_eq!(resumed["project"], serde_json::to_value(&first).unwrap());

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/character-correspondence");
    fs::copy(fixture.join("sheet.png"), work.join("references/sheet.png")).unwrap();
    ok(
        cwd,
        ["masks", "build", "--project", "Book", "--page", "p00001"],
    );
    let packet = ok(
        cwd,
        [
            "references",
            "correspondence-prepare",
            "--project",
            "Book",
            "--sources",
            fixture.join("sources.json").to_str().unwrap(),
            "--page",
            "p00001",
        ],
    );
    assert_eq!(packet["batch_count"], 1);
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
fn doctor_can_run_without_probing_a_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let report = ok(dir.path(), ["doctor", "--device", "cpu"]);
    assert_eq!(report["ok"], true);
    assert_eq!(
        report["compute"],
        serde_json::json!({
            "backend": "CPU",
            "adapter": "CPU",
            "fallback_reason": "CPU explicitly selected"
        })
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn doctor_requires_hardware_when_gpu_is_selected() {
    let dir = tempfile::tempdir().unwrap();
    let output = support::run(dir.path(), ["doctor", "--device", "gpu"]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    if output.status.success() {
        assert!(matches!(
            report["compute"]["backend"].as_str(),
            Some("Dx12" | "Vulkan")
        ));
        assert!(report["compute"]["fallback_reason"].is_null());
    } else {
        assert_eq!(report["ok"], false);
        assert_eq!(report["code"], "VALIDATION");
        assert!(
            report["message"]
                .as_str()
                .unwrap()
                .contains("Compute failed")
        );
    }
}

#[test]
fn reg_chapter_id_distinguishes_same_cover() {
    let temp = tempfile::tempdir().unwrap();
    let mut ids = Vec::new();
    for (i, shades) in [[180u8, 20], [180, 40], [180, 20], [20, 180]]
        .into_iter()
        .enumerate()
    {
        let input = temp.path().join(format!("input-{i}"));
        fs::create_dir(&input).unwrap();
        for (n, shade) in shades.into_iter().enumerate() {
            RgbImage::from_pixel(4, 4, Rgb([shade; 3]))
                .save(input.join(format!("{n}.png")))
                .unwrap();
        }
        let out = temp.path().join(format!("output-{i}"));
        ok(
            temp.path(),
            [
                "import",
                input.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ],
        );
        let project: Project = read(out.join("work/project.json"));
        ids.push(project.project_id.clone());
        // Old saved identifiers remain valid because only fresh imports derive a new ID.
        if i == 0 {
            let root = WorkRoot::open(&out).unwrap();
            let mut legacy = project;
            legacy.project_id = "comic-0123456789abcdef".into();
            fs::write(
                root.path().join("project.json"),
                serde_json::to_vec(&legacy).unwrap(),
            )
            .unwrap();
            assert_eq!(
                colorizer_ir::load_project(&root).unwrap().project_id,
                legacy.project_id
            );
        }
    }
    assert_ne!(ids[0], ids[1]);
    assert_eq!(ids[0], ids[2]);
    assert_ne!(ids[0], ids[3]);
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
