use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::{PageClassification, Sha256Digest, SourceKind, WorkRoot};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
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

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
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

fn build_rar4(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x00]);
    let main = [0x73, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0];
    out.extend_from_slice(&((crc32(&main) & 0xFFFF) as u16).to_le_bytes());
    out.extend_from_slice(&main);
    for (name, data) in files {
        let name_bytes = name.as_bytes();
        let head_size = (32 + name_bytes.len()) as u16;
        let mut head = Vec::with_capacity(usize::from(head_size) - 2);
        head.push(0x74);
        head.extend_from_slice(&0x8000u16.to_le_bytes());
        head.extend_from_slice(&head_size.to_le_bytes());
        head.extend_from_slice(&(data.len() as u32).to_le_bytes());
        head.extend_from_slice(&(data.len() as u32).to_le_bytes());
        head.push(3);
        head.extend_from_slice(&crc32(data).to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.push(20);
        head.push(0x30);
        head.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.extend_from_slice(name_bytes);
        out.extend_from_slice(&((crc32(&head) & 0xFFFF) as u16).to_le_bytes());
        out.extend_from_slice(&head);
        out.extend_from_slice(data);
    }
    let end = [0x7B, 0x00, 0x40, 0x07, 0x00];
    out.extend_from_slice(&((crc32(&end) & 0xFFFF) as u16).to_le_bytes());
    out.extend_from_slice(&end);
    out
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
