use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::WorkRoot;
use image::{Rgb, RgbImage};
use std::fs;

#[test]
fn folder_import_accepts_a_parent_directory_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("comic café");
    fs::create_dir_all(folder.join("nested")).unwrap();
    let source = RgbImage::from_pixel(8, 8, Rgb([20, 110, 240]));
    source.save(folder.join("page.png")).unwrap();
    let root = WorkRoot::create(tmp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::Folder(folder.join("nested/..")),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    assert_eq!(project.source_spec.original_name, "comic café");
    assert_eq!(project.pages.len(), 1);
    let canonical =
        image::open(root.resolve(&project.pages[0].canonical_relpath).unwrap()).unwrap();
    assert_eq!(canonical.into_rgb8(), source);
}
