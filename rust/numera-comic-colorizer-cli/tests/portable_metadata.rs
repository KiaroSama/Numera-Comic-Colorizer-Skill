//! Replay chapter import, review and delivery using the same program throughout.
#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
#[path = "../../colorizer-io/tests/support/rar.rs"]
mod rar;
#[path = "../../colorizer-io/tests/support/sidecars.rs"]
mod sidecars;
mod support;

use flow::Flow;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use support::run;

fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for &(name, bytes) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

// ZipWriter requires unique names. Rename both the local and central records
// without changing their lengths, compressed data or checksums.
fn duplicate_name(path: &Path, from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let mut bytes = fs::read(path).unwrap();
    let offsets: Vec<_> = bytes
        .windows(from.len())
        .enumerate()
        .filter_map(|(i, s)| (s == from.as_bytes()).then_some(i))
        .collect();
    assert_eq!(offsets.len(), 2);
    for i in offsets {
        bytes[i..i + from.len()].copy_from_slice(to.as_bytes());
    }
    fs::write(path, bytes).unwrap();
}

fn check_duplicate_members(f: &Flow, page: &[u8], xml: &[u8]) {
    let dir = f.temp.path();
    let path = dir.join("duplicate.cbz");
    let image = ("page-00001.png", page);
    let info = ("ComicInfo.xml", xml);
    for (alias, original, files) in [
        (
            "page-00002.png",
            image.0,
            [("page-00002.png", page), image, info],
        ),
        (
            "OtherInfo.xml",
            info.0,
            [image, ("OtherInfo.xml", b"<ComicInfo/>".as_slice()), info],
        ),
    ] {
        write_zip(&path, &files);
        duplicate_name(&path, alias, original);
        let rejected = [
            run(dir, ["import", "duplicate.cbz", "--out", "Recovered"]),
            run(
                dir,
                [
                    "qa",
                    "package",
                    "--project",
                    f.project_arg(),
                    "--package",
                    "duplicate.cbz",
                ],
            ),
        ];
        for output in rejected {
            let message = String::from_utf8_lossy(&output.stdout);
            assert!(
                !output.status.success() && message.contains("duplicate archive member"),
                "{alias}: {message}"
            );
        }
        assert!(!dir.join("Recovered/work/project.json").exists());
    }
    write_zip(&path, &[image, info]);
    assert_eq!(
        f.ok(["import", "duplicate.cbz", "--out", "Recovered"])["pages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        f.ok([
            "qa",
            "package",
            "--project",
            f.project_arg(),
            "--package",
            "duplicate.cbz"
        ])["lossless_verified"],
        true
    );
}

fn chapter(dir: &Path, name: &str, png: &[u8], xml: &str) {
    let input = dir.join(name);
    let files = [("page-00001.png", png), ("ComicInfo.xml", xml.as_bytes())];
    match name {
        "chapter.cbz" => write_zip(&input, &files),
        "chapter.cbr" => fs::write(input, rar::build_rar4(&files)).unwrap(),
        "folder" => {
            fs::create_dir_all(&input).unwrap();
            for (file, bytes) in files {
                fs::write(input.join(file), bytes).unwrap();
            }
        }
        _ => unreachable!(),
    }
}

fn rejects_metadata<const N: usize>(dir: &Path, args: [&str; N]) {
    let rejected = run(dir, args);
    assert!(!rejected.status.success(), "{args:?}");
    let message = String::from_utf8_lossy(&rejected.stdout);
    assert!(message.contains("ComicInfo.xml"), "{args:?} {message}");
}

fn verify_delivery(f: &Flow, original: &[u8]) {
    let dir = f.temp.path();
    let project = f.project_arg();
    f.review();
    f.ok(["export", "--project", project, "--out", "out.cbz"]);
    let verify = |name| ["qa", "package", "--project", project, "--package", name];
    assert_eq!(f.ok(verify("out.cbz"))["page_count"], 1);
    let mut archive = zip::ZipArchive::new(File::open(dir.join("out.cbz")).unwrap()).unwrap();
    assert_eq!(archive.len(), 2);
    let mut page = Vec::new();
    archive
        .by_name("page-00001.png")
        .unwrap()
        .read_to_end(&mut page)
        .unwrap();
    assert_eq!(page, original);
    let mut metadata = String::new();
    archive
        .by_name("ComicInfo.xml")
        .unwrap()
        .read_to_string(&mut metadata)
        .unwrap();
    assert!(metadata.contains("<Title>第１話 &amp; ★</Title>"));
    assert!(metadata.contains("<Manga>YesAndRightToLeft</Manga>"));
    if f.project().source_spec.kind == colorizer_ir::SourceKind::Cbz {
        check_duplicate_members(f, &page, metadata.as_bytes());
    }
    let changed = metadata.replacen("encoding=\"utf-8\"", "encoding=\"UTF-16\"", 1);
    assert_ne!(metadata, changed);
    let path = dir.join("copy.cbz");
    for xml in [&changed, &metadata] {
        write_zip(
            &path,
            &[("page-00001.png", &page), ("ComicInfo.xml", xml.as_bytes())],
        );
        if xml == &changed {
            rejects_metadata(dir, verify("copy.cbz"));
        } else {
            assert_eq!(f.ok(verify("copy.cbz"))["lossless_verified"], true);
        }
    }
}

#[test]
fn sidecars_recover_in_place_and_survive_delivery() {
    if let Some(extracted) = std::env::var_os("NUMERA_PORTABLE_TEST_CLI") {
        let cli = PathBuf::from(extracted);
        assert!(cli.is_absolute() && cli.is_file());
        assert_eq!(
            cli.file_name(),
            Path::new(env!("CARGO_BIN_EXE_numera-comic-colorizer")).file_name()
        );
        support::CLI.set(cli).unwrap();
        eprintln!("Using the extracted portable executable for all chapter operations.");
    }
    for name in ["folder", "chapter.cbz", "chapter.cbr"] {
        let temp = tempfile::tempdir().unwrap();
        let f = Flow {
            work: temp.path().join("Story 色/work"),
            temp,
        };
        let dir = f.temp.path();
        let png = dir.join("cover.png");
        image::RgbaImage::from_pixel(32, 24, image::Rgba([226, 51, 115, 255]))
            .save(&png)
            .unwrap();
        let original = fs::read(png).unwrap();
        let import = ["import", name, "--out", f.project_arg()];
        for &xml in sidecars::REJECTED {
            chapter(dir, name, &original, xml);
            rejects_metadata(dir, import);
            assert!(!f.work.join("project.json").exists());
        }
        chapter(dir, name, &original, sidecars::CORRECTED);
        let imported = f.ok(import);
        assert_eq!(
            imported["source_spec"]["chapter_metadata"]["title"],
            "第１話 & ★"
        );
        assert_eq!(imported["reading_direction"], "right-to-left");
        let explicit = f.ok([
            "import",
            name,
            "--out",
            "Override",
            "--reading-direction",
            "ltr",
        ]);
        assert_eq!(explicit["reading_direction"], "left-to-right");
        verify_delivery(&f, &original);
    }
}
