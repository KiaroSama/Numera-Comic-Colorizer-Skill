use super::encode_fixture;
use crate::{
    ExportFormat, ExportQuality, ExportSpec, ImportOptions, InputSpec, import_project,
    verify_package,
};
use colorizer_ir::{PageClassification, WorkRoot};
use image::{DynamicImage, ImageBuffer, ImageEncoder, Rgba, codecs::png::PngEncoder};
use lopdf::{Document, Object, ObjectId, Stream};
use std::{fs, path::Path};

const ICC: &[u8] = include_bytes!("../fixtures/sRGB-v4.icc");

fn write_opening(path: &Path, profile: Option<&[u8]>) {
    let image = DynamicImage::ImageRgba16(ImageBuffer::from_fn(16, 16, |x, y| {
        let alpha = if x == 0 { 0 } else { 32768 + y as u16 };
        Rgba([13001, 42002, 25003, alpha])
    }));
    let mut encoder = PngEncoder::new(fs::File::create(path).unwrap());
    if let Some(profile) = profile {
        encoder.set_icc_profile(profile.to_vec()).unwrap();
    }
    encoder
        .write_image(
            image.as_bytes(),
            image.width(),
            image.height(),
            image.color().into(),
        )
        .unwrap();
}

fn scan_id(doc: &Document, page_id: ObjectId) -> ObjectId {
    doc.get_dictionary(page_id)
        .unwrap()
        .get(b"Resources")
        .and_then(Object::as_dict)
        .unwrap()
        .get(b"XObject")
        .and_then(Object::as_dict)
        .unwrap()
        .get(b"Scan")
        .and_then(Object::as_reference)
        .unwrap()
}

fn stream(doc: &Document, id: ObjectId) -> &Stream {
    doc.get_object(id).and_then(Object::as_stream).unwrap()
}

#[test]
fn mixed_pdf_preserves_the_original_profile_only_for_unchanged_color() {
    let temp = tempfile::tempdir().unwrap();
    let pages = temp.path().join("pages");
    fs::create_dir(&pages).unwrap();
    write_opening(&pages.join("2.png"), Some(ICC));
    write_opening(&pages.join("10.png"), None);
    write_opening(&pages.join("11.png"), Some(ICC));
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let mut project =
        import_project(&InputSpec::Folder(pages), &ImportOptions::default(), &root).unwrap();
    assert!(project.pages.iter().all(|page| {
        page.classification == PageClassification::Colored && page.bit_depth == 16 && page.has_alpha
    }));
    assert_eq!(project.pages[0].display_name, "2.png");
    let edited = &mut project.pages[2];
    let rendered = root.path().join("rendered");
    fs::create_dir_all(&rendered).unwrap();
    fs::copy(
        root.resolve(&edited.canonical_relpath).unwrap(),
        rendered.join(format!("{}.png", edited.page_id)),
    )
    .unwrap();
    edited.layer_rev = Some(1);
    edited.rendered_rev = Some(1);
    edited.review_rev = Some(1);

    for (name, quality) in [
        ("raw", ExportQuality::Lossless),
        ("jpeg", ExportQuality::High),
    ] {
        let lossless = quality == ExportQuality::Lossless;
        let path = temp.path().join(format!("{name}.pdf"));
        encode_fixture(
            &project,
            &root,
            &ExportSpec {
                quality,
                ..ExportSpec::new(ExportFormat::Pdf, &path)
            },
        )
        .unwrap();
        assert_eq!(
            verify_package(&project, &root, &path)
                .unwrap()
                .lossless_verified,
            lossless
        );
        let doc = Document::load(&path).unwrap();
        let scans: Vec<_> = doc.page_iter().map(|id| scan_id(&doc, id)).collect();
        let first = stream(&doc, scans[0]);
        let color_space = first.dict.get(b"ColorSpace").unwrap().as_array().unwrap();
        let [Object::Name(name), Object::Reference(profile_id)] = color_space.as_slice() else {
            panic!("expected a referenced ICC profile");
        };
        assert_eq!(name.as_slice(), b"ICCBased");
        let profile_id = *profile_id;
        let profile = stream(&doc, profile_id);
        assert_eq!(profile.dict.get(b"N").unwrap().as_i64().unwrap(), 3);
        assert_eq!(
            profile.dict.get(b"Alternate").unwrap().as_name().unwrap(),
            b"DeviceRGB"
        );
        assert_eq!(profile.content.as_slice(), ICC);
        for scan in &scans[1..] {
            assert_eq!(
                stream(&doc, *scan)
                    .dict
                    .get(b"ColorSpace")
                    .unwrap()
                    .as_name()
                    .unwrap(),
                b"DeviceRGB"
            );
        }
        if lossless {
            let mask = first.dict.get(b"SMask").unwrap().as_reference().unwrap();
            assert_eq!(
                stream(&doc, mask)
                    .dict
                    .get(b"ColorSpace")
                    .unwrap()
                    .as_name()
                    .unwrap(),
                b"DeviceGray"
            );
            let mut changed = doc;
            changed
                .get_object_mut(profile_id)
                .unwrap()
                .as_stream_mut()
                .unwrap()
                .content[17] ^= 1;
            let tampered = temp.path().join("tampered.pdf");
            changed.save(&tampered).unwrap();
            assert!(
                verify_package(&project, &root, &tampered)
                    .unwrap_err()
                    .to_string()
                    .contains("PDF ICC profile differs")
            );
        } else {
            assert!(!first.dict.has(b"SMask"));
        }
    }
}

#[test]
fn incompatible_explicit_profile_blocks_pdf_publication() {
    let mut profile = ICC.to_vec();
    profile[16..20].copy_from_slice(b"CMYK");
    let error = blocked_icc_publication(&profile);
    assert!(error.contains("ICC profile is incompatible"), "{error}");
}

#[test]
fn malformed_icc_tag_tables_block_pdf_publication() {
    let mut missing_table = ICC[..132].to_vec();
    missing_table[..4].copy_from_slice(&132u32.to_be_bytes());

    let mut invalid_offset = ICC.to_vec();
    invalid_offset[136..140].copy_from_slice(&u32::MAX.to_be_bytes());

    let mut invalid_size = ICC.to_vec();
    invalid_size[140..144].copy_from_slice(&u32::MAX.to_be_bytes());

    for profile in [missing_table, invalid_offset, invalid_size] {
        let error = blocked_icc_publication(&profile);
        assert!(error.contains("malformed ICC tag table"), "{error}");
    }
}

fn blocked_icc_publication(profile: &[u8]) -> String {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("opening.png");
    write_opening(&input, Some(profile));
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let output = temp.path().join("blocked.pdf");
    let error = encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Pdf, &output),
    )
    .unwrap_err();
    assert!(!output.exists());
    error.to_string()
}
