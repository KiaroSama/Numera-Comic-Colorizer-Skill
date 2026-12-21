#[path = "support/rar.rs"]
mod rar;

use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::{ColorizerError, PageClassification, Sha256Digest, SourceKind, WorkRoot};
use flate2::Crc;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use rar::build_rar4;
use std::{fs, io::Cursor};

// 383-byte RAR5 archive built with WinRAR 7.23 holding 01-cover.png (4x4 colored) and 02-bw.png (4x4 monochrome).
const RAR5_HEX: &str = concat!(
    "526172211a070100f3e182eb0b0105070006010180808000b5ba48422802030b840104840120a5b340a28000000c",
    "30312d636f7665722e706e670a03024262ecb82e7fdd0189504e470d0a1a0a0000000d4948445200000004000000",
    "040806000000a9f19e7e000000017352474200aece1ce90000000467414d410000b18f0bfc610500000009704859",
    "7300000ec300000ec301c76fa8640000001949444154185763d00858f51f19338009060654010c15c818003d3020",
    "ef1c8e4b3a0000000049454e44ae42608264471cef2502030b840104840120c7adb6da8000000930322d62772e70",
    "6e670a0302fbe4edb82e7fdd0189504e470d0a1a0a0000000d4948445200000004000000040806000000a9f19e7e",
    "000000017352474200aece1ce90000000467414d410000b18f0bfc6105000000097048597300000ec300000ec301",
    "c76fa8640000001949444154185763f8f0e1c37f64cc002618185005305420630098953a219de161060000000049",
    "454e44ae4260821d77565103050400"
);

fn decode_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn encode_png(rgb: [u8; 3]) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(16, 16, Rgba([rgb[0], rgb[1], rgb[2], 255]));
    for i in 2..14 {
        img.put_pixel(i, 2, Rgba([0, 0, 0, 255]));
        img.put_pixel(i, 13, Rgba([0, 0, 0, 255]));
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn imports_real_rar5_cbr_byte_for_byte() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("chapter-rar5.cbr");
    fs::write(&archive, decode_hex(RAR5_HEX)).unwrap();
    let root = WorkRoot::create(tmp.path().join("work-rar5")).unwrap();
    let project =
        import_project(&InputSpec::Cbr(archive), &ImportOptions::default(), &root).unwrap();
    assert_eq!(project.source_spec.kind, SourceKind::Cbr);
    assert_eq!(project.pages.len(), 2);
    assert_eq!(project.pages[0].display_name, "01-cover.png");
    assert_eq!(project.pages[0].classification, PageClassification::Colored);
    assert_eq!(
        project.pages[0].original_sha256.as_str(),
        "15c275bfab596f89aaee1e08681949e3e936afb23f120fa8a23d164f3e37c594"
    );
    assert_eq!(project.pages[1].display_name, "02-bw.png");
    assert_eq!(
        project.pages[1].classification,
        PageClassification::Monochrome
    );
    assert_eq!(
        project.pages[1].original_sha256.as_str(),
        "e06a209a1418d2b4663498d9a703c4dec7b4d59420df4b9937d88952a9632e10"
    );
}

#[test]
fn reg_container_custody_retained_archives_and_page_originals_have_distinct_checks() {
    use colorizer_ir::load_project;
    let temp = tempfile::tempdir().unwrap();
    for format in ["cbr", "cbz"] {
        let archive = temp.path().join(format!("chapter.{format}"));
        let cover = encode_png([40, 80, 170]);
        let info = b"<ComicInfo><Title>Test</Title></ComicInfo>";
        let input = if format == "cbr" {
            fs::write(
                &archive,
                build_rar4(&[("01-cover.png", &cover), ("ComicInfo.xml", info)]),
            )
            .unwrap();
            InputSpec::Cbr(archive.clone())
        } else {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [
                ("01-cover.png", cover.as_slice()),
                ("ComicInfo.xml", info.as_slice()),
            ] {
                zip.start_file(name, options).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
            InputSpec::Cbz(archive.clone())
        };
        let root = WorkRoot::create(temp.path().join(format)).unwrap();
        let project = import_project(&input, &ImportOptions::default(), &root).unwrap();
        let container = root.path().join(format!("originals/book.{format}"));
        let original_archive = fs::read(&archive).unwrap();
        assert_eq!(fs::read(&container).unwrap(), original_archive);
        assert_eq!(
            project
                .source_spec
                .chapter_metadata
                .as_ref()
                .unwrap()
                .title
                .as_deref(),
            Some("Test")
        );
        fs::write(&container, b"disposable modified container").unwrap();
        assert_eq!(load_project(&root).unwrap(), project);
        fs::write(&container, original_archive).unwrap();
        let page = root.resolve(&project.pages[0].original_relpath).unwrap();
        fs::write(&page, b"changed page").unwrap();
        assert!(matches!(
            load_project(&root),
            Err(ColorizerError::DigestMismatch(_))
        ));
    }
}

#[test]
fn imports_real_rar4_cbr_byte_for_byte() {
    let tmp = tempfile::tempdir().unwrap();
    let cover = encode_png([40, 80, 170]);
    let page = encode_png([240, 240, 240]);
    let archive = tmp.path().join("chapter-rar4.cbr");
    fs::write(
        &archive,
        build_rar4(&[("01-cover.png", &cover), ("02-bw.png", &page)]),
    )
    .unwrap();
    let root = WorkRoot::create(tmp.path().join("work-rar4")).unwrap();
    let project =
        import_project(&InputSpec::Cbr(archive), &ImportOptions::default(), &root).unwrap();
    assert_eq!(project.source_spec.kind, SourceKind::Cbr);
    assert_eq!(project.pages.len(), 2);
    assert_eq!(project.pages[0].classification, PageClassification::Colored);
    assert_eq!(
        project.pages[0].original_sha256,
        Sha256Digest::from_bytes(&cover)
    );
    assert_eq!(
        project.pages[1].classification,
        PageClassification::Monochrome
    );
    assert_eq!(
        project.pages[1].original_sha256,
        Sha256Digest::from_bytes(&page)
    );
}

#[test]
fn rejects_encrypted_cbr_cleanly() {
    let error = reject_rar4_with_flag(7 + 13, 0x0004); // LHD_PASSWORD on the file header.
    assert!(
        matches!(error, ColorizerError::UnsupportedInput(ref details) if details.contains("encrypted")),
        "{error}"
    );
}

#[test]
fn rejects_multivolume_cbr_cleanly() {
    let error = reject_rar4_with_flag(7, 0x0001); // MHD_VOLUME on the archive header.
    assert!(
        matches!(error, ColorizerError::UnsupportedInput(ref details) if details.contains("multi-volume")),
        "{error}"
    );
}

fn reject_rar4_with_flag(offset: usize, flag: u16) -> ColorizerError {
    let page = encode_png([240, 240, 240]);
    let mut rar = build_rar4(&[("01.png", &page)]);
    let size = usize::from(u16::from_le_bytes([rar[offset + 5], rar[offset + 6]]));
    let header = &mut rar[offset..offset + size];
    let flags = u16::from_le_bytes([header[3], header[4]]) | flag;
    header[3..5].copy_from_slice(&flags.to_le_bytes());
    let mut crc = Crc::new();
    crc.update(&header[2..]);
    header[..2].copy_from_slice(&crc.sum().to_le_bytes()[..2]);

    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("chapter.cbr");
    fs::write(&archive, rar).unwrap();
    let root = WorkRoot::create(tmp.path().join("workspace")).unwrap();
    let error =
        import_project(&InputSpec::Cbr(archive), &ImportOptions::default(), &root).unwrap_err();
    assert!(!root.path().join("project.json").try_exists().unwrap());
    error
}
