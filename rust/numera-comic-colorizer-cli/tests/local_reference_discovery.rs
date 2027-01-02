mod support;

use colorizer_ir::{PageClassification, Project, ReferenceBankFile, Sha256Digest};
use image::{Rgb, RgbImage};
use std::fs;
use support::{chapter, ok, read};

#[test]
fn local_discovery_keeps_first_attribution_for_repeated_colored_pages() {
    let (temp, input) = chapter().unwrap();
    let cwd = temp.path();
    let first = input.join("01-cover.png");
    RgbImage::from_pixel(16, 16, Rgb([200, 20, 80]))
        .save(&first)
        .unwrap();
    fs::copy(&first, input.join("02-cover-repeat.png")).unwrap();
    RgbImage::from_pixel(16, 16, Rgb([20, 200, 80]))
        .save(input.join("03-other.png"))
        .unwrap();
    RgbImage::from_pixel(16, 16, Rgb([127; 3]))
        .save(input.join("04-mono.png"))
        .unwrap();

    ok(cwd, ["import", input.to_str().unwrap(), "--out", "story"]);
    let work = cwd.join("story/work");
    let project: Project = read(work.join("project.json"));
    assert_eq!(project.pages.len(), 4);
    assert_ne!(project.pages[0].page_id, project.pages[1].page_id);
    assert_eq!(
        project.pages[0].original_sha256,
        project.pages[1].original_sha256
    );
    assert_eq!(
        project.pages[3].classification,
        PageClassification::Monochrome
    );
    let originals: Vec<_> = project
        .pages
        .iter()
        .flat_map(|page| [&page.original_relpath, &page.canonical_relpath])
        .map(|path| {
            let path = work.join(path.as_str());
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();

    let discover = ["references", "discover", "--project", "story"];
    let output = ok(cwd, discover);
    assert_eq!(output["reference_count"], 2);
    assert_eq!(output["added"].as_array().unwrap().len(), 2);
    let bank_path = work.join("references/bank.json");
    let bank: ReferenceBankFile = read(&bank_path);
    assert_eq!(bank.records.len(), 2);
    for (record, page) in bank
        .records
        .iter()
        .zip([&project.pages[0], &project.pages[2]])
    {
        assert_eq!(record.ref_id, format!("local-{}", page.page_id));
        assert_eq!(record.attribution.as_ref(), Some(&page.display_name));
        assert_eq!(record.crop_rect, Some([0, 0, 16, 16]));
        assert_eq!(
            record.sha256,
            Sha256Digest::from_file(work.join(record.local_relpath.as_str())).unwrap()
        );
    }
    assert_ne!(bank.records[0].sha256, bank.records[1].sha256);
    let png_count = || {
        fs::read_dir(work.join("references"))
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|e| e == "png")
            })
            .count()
    };
    assert_eq!(png_count(), 2);
    assert!(
        !work
            .join(format!("references/local-{}.png", project.pages[1].page_id))
            .exists()
    );
    let committed = fs::read(&bank_path).unwrap();
    let repeat = ok(cwd, discover);
    assert_eq!(repeat["added"].as_array().unwrap().len(), 0);
    assert_eq!(repeat["reference_count"], 2);
    assert_eq!(fs::read(&bank_path).unwrap(), committed);
    assert_eq!(png_count(), 2);
    for (path, bytes) in originals {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    let after: Project = read(work.join("project.json"));
    assert_eq!(after.pages.len(), 4);
}
