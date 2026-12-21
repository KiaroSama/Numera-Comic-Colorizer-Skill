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
fn reg_pdf_fields_resolve_indirect_subtype_and_dimensions() {
    for mode in ["direct", "size", "subtype", "both", "bad", "zero", "large"] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.pdf");
        let mut doc = Document::load_mem(&make_pdf("external", 16)).unwrap();
        let image = doc
            .objects
            .iter()
            .find_map(|(&id, value)| {
                value
                    .as_stream()
                    .ok()
                    .filter(|s| {
                        s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
                    })
                    .map(|_| id)
            })
            .unwrap();
        let size = doc.add_object(Object::Integer(match mode {
            "zero" => 0,
            "large" => i64::from(u32::MAX),
            _ => 16,
        }));
        let subtype = doc.add_object(Object::Name(b"Image".to_vec()));
        let missing = doc.new_object_id();
        let stream = doc.get_object_mut(image).unwrap().as_stream_mut().unwrap();
        if matches!(mode, "size" | "both" | "bad" | "zero" | "large") {
            stream
                .dict
                .set("Width", if mode == "bad" { missing } else { size });
            stream.dict.set("Height", size);
        }
        if matches!(mode, "subtype" | "both") {
            stream.dict.set("Subtype", subtype);
        }
        doc.save(&path).unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let input = InputSpec::Pdf(path.clone());
        let options = ImportOptions {
            pdf_dpi: 72.0,
            ..Default::default()
        };
        let result = import_project(&input, &options, &root);
        let project = if matches!(mode, "bad" | "zero" | "large") {
            assert!(result.is_err(), "{mode}");
            assert!(!root.path().join("project.json").exists());
            fs::write(&path, make_pdf("external", 16)).unwrap();
            import_project(&input, &options, &root).unwrap()
        } else {
            result.unwrap()
        };
        let image = image::open(root.resolve(&project.pages[0].canonical_relpath).unwrap())
            .unwrap()
            .into_rgb8();
        let color = image.get_pixel(8, 8).0;
        assert!(
            color[0] <= 4 && color[1] >= 251 && color[2] <= 4,
            "{mode}: {color:?}"
        );
    }
}

#[test]
fn reg_type3_inline_draws_green_with_local_or_inherited_color_name() {
    for local in [false, true] {
        let mut doc = Document::load_mem(&make_pdf("inline", 16)).unwrap();
        let page = doc.page_iter().next().unwrap();
        let id = doc.get_page_contents(page)[0];
        let mut artwork =
            b"16 0 d0 q 16 0 0 16 0 0 cm BI /W 16 /H 16 /BPC 8 /CS /Ink /F /DCT ID ".to_vec();
        artwork.extend_from_slice(GREEN);
        artwork.extend_from_slice(b" EI Q\n");
        let glyph = doc.add_object(Stream::new(dictionary! {}, artwork));
        let mut font = dictionary! {
            "Type"=>"Font", "Subtype"=>"Type3", "FontBBox"=>vec![0.into(),0.into(),16.into(),16.into()],
            "FontMatrix"=>vec![1.into(),0.into(),0.into(),1.into(),0.into(),0.into()],
            "CharProcs"=>dictionary! {"A"=>glyph}, "Encoding"=>dictionary! {"Differences"=>vec![65.into(),Object::from("A")]},
            "FirstChar"=>65, "LastChar"=>65, "Widths"=>vec![16.into()]
        };
        let ink = dictionary! {"ColorSpace"=>dictionary! {"Ink"=>"DeviceRGB"}};
        if local {
            font.set("Resources", ink.clone());
        }
        let font = doc.add_object(font);
        let mut resources = if local {
            dictionary! {}
        } else {
            ink
        };
        resources.set("Font", dictionary! {"Letters"=>font});
        let dictionary = doc.get_dictionary_mut(page).unwrap();
        dictionary.set("Resources", resources);
        dictionary.set("MediaBox", vec![0.into(), 0.into(), 32.into(), 16.into()]);
        doc.set_object(
            id,
            Stream::new(
                dictionary! {},
                b"BT /Letters 1 Tf (A) Tj ET 1 0 0 rg 16 0 16 16 re f\n".to_vec(),
            ),
        );
        let tmp = tempfile::tempdir().unwrap();
        let input = tmp.path().join("glyph.pdf");
        doc.save(&input).unwrap();
        let root = WorkRoot::create(tmp.path().join("work")).unwrap();
        let project = import_project(
            &InputSpec::Pdf(input),
            &ImportOptions {
                pdf_dpi: 72.0,
                ..Default::default()
            },
            &root,
        )
        .unwrap();
        let raster = image::open(root.resolve(&project.pages[0].canonical_relpath).unwrap())
            .unwrap()
            .into_rgb8();
        let green = raster.get_pixel(8, 8).0;
        let red = raster.get_pixel(24, 8).0;
        assert!(
            green[0] <= 4 && green[1] >= 251 && green[2] <= 4,
            "{green:?}"
        );
        assert!(red[0] >= 251 && red[1] <= 4 && red[2] <= 4, "{red:?}");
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

#[test]
fn pdf_color_transform_obeys_adobe_markers_and_the_three_component_default() {
    use colorizer_vision::still::split_pdf_jpeg;
    let samples = |bytes: &[u8], param| split_pdf_jpeg(bytes, (16, 16), param).unwrap().unwrap();
    let rgb = samples(GREEN, Some(0));
    let green = samples(GREEN, Some(1));
    assert_ne!(rgb, green);
    assert!(split_pdf_jpeg(GREEN, (16, 16), Some(2)).is_err());

    // Do not let decoder heuristics choose RGB based on component names.
    let mut named = GREEN.to_vec();
    for (index, &name) in b"RGB".iter().enumerate() {
        let id = 30 + 3 * index;
        assert_eq!(named[id], index as u8);
        named[id] = name;
        let start = named
            .windows(6)
            .position(|s| s == [0xff, 0xda, 0, 8, 1, index as u8])
            .unwrap();
        named[start + 5] = name;
    }
    assert_eq!(samples(&named, None), green);
    for (marker, param, expected) in [(1, 0, &green), (0, 1, &rgb)] {
        let mut bytes = named.clone();
        let mut app = b"\xff\xee\0\x0eAdobe\0\x64\0\0\0\0".to_vec();
        app.push(marker);
        bytes.splice(2..2, app);
        assert_eq!(&samples(&bytes, Some(param)), expected);
    }
}

#[test]
fn pdf_import_ignores_oversized_orphan_forms_and_keeps_referenced_forms() {
    let mut doc = Document::load_mem(&make_pdf("inline", 16)).unwrap();
    let page = doc.page_iter().next().unwrap();
    let id = doc.get_page_contents(page)[0];
    let inline = doc
        .get_object(id)
        .unwrap()
        .as_stream()
        .unwrap()
        .content
        .clone();
    let form = dictionary! {
        "Type"=>"XObject","Subtype"=>"Form",
        "BBox"=>vec![0.into(),0.into(),16.into(),16.into()],
        "Resources"=>dictionary! {}
    };
    let mut orphan = Stream::new(form.clone(), vec![b' '; (16 << 20) + 1]);
    orphan.compress().unwrap();
    doc.add_object(orphan);
    let used = doc.add_object(Stream::new(form, inline));
    doc.get_dictionary_mut(page).unwrap().set(
        "Resources",
        dictionary! {"XObject"=>dictionary! {"Panel"=>used}},
    );
    doc.set_object(id, Stream::new(dictionary! {}, b"/Panel Do\n".to_vec()));
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("form.pdf");
    doc.save(&path).unwrap();
    let root = WorkRoot::create(temp.path()).unwrap();
    let options = ImportOptions {
        pdf_dpi: 72.0,
        ..Default::default()
    };
    let project = import_project(&InputSpec::Pdf(path), &options, &root).unwrap();
    let image = image::open(root.resolve(&project.pages[0].canonical_relpath).unwrap())
        .unwrap()
        .into_rgb8();
    let p = image.get_pixel(8, 8);
    assert!(p[0] <= 4 && p[1] >= 251 && p[2] <= 4, "{p:?}");
}

#[test]
fn named_colors_and_fragmented_inline_images_keep_their_page_context() {
    for (layout, valid) in [
        ("inline", true),
        ("xobject", true),
        ("form", true),
        ("shared", true),
        ("wrong", false),
        ("missing", false),
        ("conflict", false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("named.pdf");
        let mut doc = Document::load_mem(&make_pdf("inline", 16)).unwrap();
        let page = doc.page_iter().next().unwrap();
        let parent = doc
            .get_dictionary(page)
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        let alias = doc.add_object(Object::from("DeviceRGB"));
        let rgb = dictionary! {"ColorSpace"=>dictionary! {"PanelRGB"=>alias}};
        let gray = dictionary! {"ColorSpace"=>dictionary! {"PanelRGB"=>"DeviceGray"}};
        let mut resources = rgb.clone();
        let mut first = b"q 16 0 0 16 0 0 cm BI /W 16 /H 16 /BPC 8 /CS /PanelRGB /F /DCT ".to_vec();
        let mut second = b"ID ".to_vec();
        second.extend_from_slice(&GREEN[..105]);
        let mut last = GREEN[105..].to_vec();
        last.extend_from_slice(b" EI Q\n");
        let ids = match layout {
            "xobject" => {
                let image = doc.add_object(Stream::new(
                    dictionary! {
                        "Type"=>"XObject", "Subtype"=>"Image", "Width"=>16, "Height"=>16,
                        "BitsPerComponent"=>8, "ColorSpace"=>"PanelRGB", "Filter"=>"DCTDecode"
                    },
                    GREEN.to_vec(),
                ));
                resources.set("XObject", dictionary! {"Photo"=>image});
                vec![doc.add_object(Stream::new(
                    dictionary! {},
                    b"q 16 0 0 16 0 0 cm /Photo Do Q".to_vec(),
                ))]
            }
            "form" => {
                first.extend(second);
                first.extend(last);
                let form = doc.add_object(Stream::new(
                    dictionary! {
                        "Type"=>"XObject","Subtype"=>"Form",
                        "BBox"=>vec![0.into(),0.into(),16.into(),16.into()],
                        "Resources"=>rgb.clone()
                    },
                    first,
                ));
                resources = gray.clone();
                resources.set("XObject", dictionary! {"Panel"=>form});
                vec![doc.add_object(Stream::new(dictionary! {}, b"/Panel Do".to_vec()))]
            }
            _ => {
                if layout == "wrong" {
                    resources = gray.clone();
                }
                if layout == "missing" {
                    resources = dictionary! {};
                }
                [first, second, last]
                    .into_iter()
                    .map(|part| {
                        let mut stream = Stream::new(dictionary! {}, part);
                        stream.compress().unwrap();
                        doc.add_object(stream)
                    })
                    .collect()
            }
        };
        let array = doc.add_object(Object::Array(
            ids.into_iter().map(Object::Reference).collect(),
        ));
        let p = doc.get_dictionary_mut(page).unwrap();
        p.remove(b"Resources");
        p.set("Contents", array);
        doc.get_dictionary_mut(parent)
            .unwrap()
            .set("Resources", resources);
        let shared = matches!(layout, "shared" | "conflict");
        if shared {
            let mut copy = doc.get_dictionary(page).unwrap().clone();
            copy.set("Resources", if valid { rgb } else { gray });
            let other = doc.add_object(copy);
            let pages = doc.get_dictionary_mut(parent).unwrap();
            pages.set(
                "Kids",
                vec![Object::Reference(page), Object::Reference(other)],
            );
            pages.set("Count", 2);
        }
        doc.save(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let options = ImportOptions {
            pdf_dpi: 72.0,
            ..Default::default()
        };
        let project = import_project(&InputSpec::Pdf(path.clone()), &options, &root);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        if !valid {
            assert!(project.is_err(), "{layout}");
            continue;
        }
        let project = project.unwrap_or_else(|e| panic!("{layout}: {e}"));
        assert_eq!(project.pages.len(), if shared { 2 } else { 1 });
        for page in project.pages {
            let rgb = image::open(root.resolve(&page.canonical_relpath).unwrap())
                .unwrap()
                .into_rgb8();
            assert_eq!(rgb.dimensions(), (16, 16));
            for p in rgb.pixels() {
                assert!(p[0] <= 4 && p[1] >= 251 && p[2] <= 4, "{layout}: {p:?}");
            }
        }
    }
}
