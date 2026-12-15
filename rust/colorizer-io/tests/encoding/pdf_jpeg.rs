use super::encode_fixture;
use crate::{ExportFormat, ExportSpec, ImportOptions, InputSpec, import_project, verify_package};
use colorizer_ir::{Sha256Digest, WorkRoot};
use hayro::{RenderCache, hayro_syntax::Pdf};
use lopdf::{Document, Object, Stream, dictionary};
use std::fs;

const GREEN: &[u8] = include_bytes!("../../../../tests/fixtures/rasters/split-green.jpg");

fn make_pdf(layout: &str, width: i64) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut resources = dictionary! {};
    let mut instructions = b"q 16 0 0 16 0 0 cm ".to_vec();
    if layout == "inline" {
        instructions.extend_from_slice(b"BI /W 16 /H 16 /BPC 8 /CS /RGB /F /DCT ID ");
        instructions.extend_from_slice(GREEN);
        instructions.extend_from_slice(b" EI Q\n");
    } else {
        let mut data = GREEN.to_vec();
        let mut fields = dictionary! {
            "Type"=>"XObject","Subtype"=>"Image","Width"=>width,"Height"=>16,
            "BitsPerComponent"=>8,"ColorSpace"=>"DeviceRGB","Filter"=>"DCTDecode"
        };
        match layout {
            "wrapped" => {
                data = crate::export::zlib(GREEN).unwrap();
                fields.set(
                    "Filter",
                    vec![Object::from("FlateDecode"), Object::from("DCTDecode")],
                );
                fields.set(
                    "DecodeParms",
                    vec![
                        Object::Null,
                        Object::Dictionary(dictionary! {"ColorTransform"=>1}),
                    ],
                );
            }
            "ordinary" => {
                let mut out = std::io::Cursor::new(Vec::new());
                image::RgbImage::from_pixel(16, 16, image::Rgb([0u8, 255, 0]))
                    .write_to(&mut out, image::ImageFormat::Jpeg)
                    .unwrap();
                data = out.into_inner();
            }
            "truncated" => data.truncate(276),
            "external" => {}
            _ => unreachable!(),
        }
        let image = doc.add_object(Stream::new(fields, data));
        resources.set("XObject", dictionary! {"Swatch"=>image});
        instructions.extend_from_slice(b"/Swatch Do Q\n");
    }
    let contents = doc.add_object(Stream::new(dictionary! {}, instructions));
    let page = doc.add_object(dictionary! {
        "Type"=>"Page","Parent"=>pages,"Contents"=>contents,"Resources"=>resources,
        "MediaBox"=>vec![0.into(),0.into(),16.into(),16.into()]
    });
    doc.set_object(
        pages,
        dictionary! {"Type"=>"Pages", "Count"=>1, "Kids"=>vec![Object::Reference(page)]},
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn pdf_green_matches_the_loose_jpeg_for_images_wrappers_and_inline_data() {
    for layout in ["external", "wrapped", "inline", "ordinary"] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.pdf");
        let bytes = make_pdf(layout, 16);
        fs::write(&path, &bytes).unwrap();
        let raw = Pdf::new(bytes.clone()).unwrap();
        let pix = hayro::render(
            raw.pages().first().unwrap(),
            &RenderCache::new(),
            &Default::default(),
            &Default::default(),
            &Default::default(),
        );
        let before = &pix.data()[8 * 16 + 8];
        let root = WorkRoot::create(temp.path()).unwrap();
        let options = ImportOptions {
            pdf_dpi: 72.0,
            ..ImportOptions::default()
        };
        let project = import_project(&InputSpec::Pdf(path.clone()), &options, &root).unwrap();
        let page = &project.pages[0];
        assert_eq!(page.original_sha256, Sha256Digest::from_bytes(&bytes));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(
            fs::read(root.resolve(&page.original_relpath).unwrap()).unwrap(),
            bytes
        );
        let rgb = image::open(root.resolve(&page.canonical_relpath).unwrap())
            .unwrap()
            .into_rgb8();
        assert_eq!(rgb.dimensions(), (16, 16));
        println!(
            "PDF {layout} at (8,8) raw renderer {:?}, imported {:?}",
            [before.r, before.g, before.b],
            rgb.get_pixel(8, 8).0
        );
        for p in rgb.pixels() {
            assert!(
                p[0] <= 4 && p[1] >= 251 && p[2] <= 4,
                "{layout} produced {p:?}"
            );
        }
        let out = ExportSpec::new(ExportFormat::Pdf, temp.path().join("approved.pdf"));
        encode_fixture(&project, &root, &out).unwrap();
        assert!(
            verify_package(&project, &root, &out.path)
                .unwrap()
                .lossless_verified
        );
    }
}

#[test]
fn rejected_embedded_scan_can_be_corrected_in_the_same_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("retry.pdf");
    let input = InputSpec::Pdf(path.clone());
    let root = WorkRoot::create(temp.path()).unwrap();
    let mut options = ImportOptions {
        pdf_dpi: 72.0,
        ..Default::default()
    };
    for (layout, width, budget) in [
        ("external", 15, 256),
        ("truncated", 16, 256),
        ("external", 16, 255),
    ] {
        fs::write(&path, make_pdf(layout, width)).unwrap();
        options.max_pixels_per_page = budget;
        assert!(import_project(&input, &options, &root).is_err());
        assert!(!root.path().join("project.json").exists());
    }
    options.max_pixels_per_page = 256;
    assert!(import_project(&input, &options, &root).is_ok());
}
