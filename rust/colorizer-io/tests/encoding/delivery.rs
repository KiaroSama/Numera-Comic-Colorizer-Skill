use super::encode_fixture;
use crate::{
    ExportFormat, ExportQuality, ExportSpec, ImportOptions, InputSpec, import_project,
    verify_package,
};
use colorizer_ir::{Project, WorkRoot};
use lopdf::{Document, Object, ObjectId};
use std::{fs, io::Write, path::Path};

fn chapter(dir: &Path, count: usize) -> (Project, WorkRoot) {
    let source = dir.join("chapter");
    fs::create_dir(&source).unwrap();
    for i in 0..count {
        image::ImageBuffer::from_pixel(192, 128, image::Rgba([4000u16, 56000, 15000, 65535]))
            .save(source.join(format!("{i}.png")))
            .unwrap();
    }
    let root = WorkRoot::create(dir).unwrap();
    let project =
        import_project(&InputSpec::Folder(source), &ImportOptions::default(), &root).unwrap();
    (project, root)
}

fn encode(project: &Project, root: &WorkRoot, path: &Path, quality: ExportQuality) -> Document {
    let mut spec = ExportSpec::new(ExportFormat::Pdf, path);
    spec.quality = quality;
    encode_fixture(project, root, &spec).unwrap();
    Document::load(path).unwrap()
}

fn scan(doc: &Document, page: ObjectId) -> ObjectId {
    let mut fields = doc.get_dictionary(page).unwrap();
    for key in [b"Resources".as_slice(), b"XObject"] {
        fields = fields.get(key).unwrap().as_dict().unwrap();
    }
    fields.get(b"Scan").unwrap().as_reference().unwrap()
}

#[test]
fn pdf_tree_counts_and_parent_links_must_agree_with_all_page_visits() {
    let temp = tempfile::tempdir().unwrap();
    let (project, root) = chapter(temp.path(), 2);
    let path = temp.path().join("clean.pdf");
    let original = encode(&project, &root, &path, ExportQuality::Lossless);
    let tree = original
        .catalog()
        .unwrap()
        .get(b"Pages")
        .unwrap()
        .as_reference()
        .unwrap();
    let page = original.page_iter().next().unwrap();
    for change in ["count", "parent", "duplicate", "missing"] {
        let mut doc = original.clone();
        let d = doc.get_object_mut(tree).unwrap().as_dict_mut().unwrap();
        match change {
            "count" => d.set("Count", 1),
            "missing" => {
                d.remove(b"Count");
            }
            "duplicate" => d.set("Kids", vec![Object::Reference(page); 2]),
            "parent" => doc
                .get_object_mut(page)
                .unwrap()
                .as_dict_mut()
                .unwrap()
                .set("Parent", page),
            _ => unreachable!(),
        }
        let changed = temp.path().join("changed.pdf");
        doc.save(&changed).unwrap();
        assert!(
            verify_package(&project, &root, &changed).is_err(),
            "accepted {change}"
        );
    }
    assert!(
        verify_package(&project, &root, &path)
            .unwrap()
            .lossless_verified
    );
}

#[test]
fn pdf_rejects_missing_checksums_and_extra_data_even_when_pixels_are_complete() {
    let temp = tempfile::tempdir().unwrap();
    let (project, root) = chapter(temp.path(), 1);
    let path = temp.path().join("clean.pdf");
    let original = encode(&project, &root, &path, ExportQuality::Lossless);
    let id = scan(&original, original.page_iter().next().unwrap());
    let alpha = original
        .get_object(id)
        .unwrap()
        .as_stream()
        .unwrap()
        .dict
        .get(b"SMask")
        .unwrap()
        .as_reference()
        .unwrap();
    for stream in [id, alpha] {
        for remove in [0, 1, 2, 3, 4] {
            let mut doc = original.clone();
            let object = doc.get_object_mut(stream).unwrap().as_stream_mut().unwrap();
            let mut samples = object.content.clone();
            if remove == 0 {
                samples.push(0)
            } else {
                samples.truncate(samples.len() - remove)
            }
            object.set_content(samples);
            let changed = temp.path().join("modified.pdf");
            doc.save(&changed).unwrap();
            assert!(
                verify_package(&project, &root, &changed).is_err(),
                "accepted stream {stream:?}, removed {remove}"
            );
        }
    }
    assert!(verify_package(&project, &root, &path).is_ok());
}

#[test]
fn pdf_jpeg_cannot_use_exif_to_disagree_with_the_viewer() {
    let temp = tempfile::tempdir().unwrap();
    let (project, root) = chapter(temp.path(), 1);
    let path = temp.path().join("compressed.pdf");
    let original = encode(&project, &root, &path, ExportQuality::High);
    let id = scan(&original, original.page_iter().next().unwrap());
    for orientation in [1, 2, 3, 4] {
        let mut doc = original.clone();
        let stream = doc.get_object_mut(id).unwrap().as_stream_mut().unwrap();
        let mut app =
            b"\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        app.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        let mut bytes = stream.content.clone();
        bytes.splice(2..2, app);
        stream.set_content(bytes);
        let changed = temp.path().join("rotated.pdf");
        doc.save(&changed).unwrap();
        assert_eq!(
            verify_package(&project, &root, &changed).is_ok(),
            orientation == 1
        );
    }
}

#[test]
fn mixed_delivery_cannot_be_labeled_as_a_uniform_jpeg_export() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (project, root) = chapter(dir, 2);
    let mut raw = encode(
        &project,
        &root,
        &dir.join("clean.pdf"),
        ExportQuality::Lossless,
    );
    let jpeg = encode(
        &project,
        &root,
        &dir.join("compressed.pdf"),
        ExportQuality::High,
    );
    let first = scan(&raw, raw.page_iter().next().unwrap());
    let other = scan(&jpeg, jpeg.page_iter().next().unwrap());
    let obj = jpeg.get_object(other).unwrap();
    raw.set_object(first, obj.clone());
    let mixed = dir.join("mixed.pdf");
    raw.save(&mixed).unwrap();
    assert!(verify_package(&project, &root, &mixed).is_err());
    let folder = dir.join("mixed");
    fs::create_dir(&folder).unwrap();
    let cbz = dir.join("mixed.cbz");
    let mut zip = zip::ZipWriter::new(fs::File::create(&cbz).unwrap());
    let second = fs::read(root.resolve(&project.pages[1].original_relpath).unwrap()).unwrap();
    for (name, bytes) in [
        ("0001.jpg", &obj.as_stream().unwrap().content),
        ("page-00002.png", &second),
    ] {
        fs::write(folder.join(name), bytes).unwrap();
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    drop(zip.finish().unwrap());
    for path in [cbz, folder] {
        let err = verify_package(&project, &root, &path).unwrap_err();
        assert!(err.to_string().contains("mixed"), "{err}");
    }
}

#[test]
fn originals_of_different_formats_still_form_a_lossless_cbz() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("sources");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("1.jpg"),
        include_bytes!("../../../../tests/fixtures/rasters/split-green.jpg"),
    )
    .unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([5u8, 205, 20]))
        .save(source.join("2.png"))
        .unwrap();
    let root = WorkRoot::create(dir).unwrap();
    let project =
        import_project(&InputSpec::Folder(source), &ImportOptions::default(), &root).unwrap();
    let spec = ExportSpec::new(ExportFormat::Cbz, dir.join("original.cbz"));
    assert!(
        encode_fixture(&project, &root, &spec)
            .unwrap()
            .lossless_verified
    );
    assert!(
        verify_package(&project, &root, &spec.path)
            .unwrap()
            .lossless_verified
    );
}

#[test]
fn reg_jpeg_passthrough_skips_original_comparison_for_recompression() {
    use crate::export::{PASSTHROUGH_DECODES, page_buffer};
    let temp = tempfile::tempdir().unwrap();
    let original = include_bytes!("../../../../tests/fixtures/rasters/split-green.jpg");
    let input = temp.path().join("swatch.jpg");
    fs::write(&input, original).unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let page = &project.pages[0];
    PASSTHROUGH_DECODES.with(|count| count.set(0));
    let (jpeg_pixels, bytes, ext) =
        page_buffer(page, &root, ExportFormat::Cbz, false, false).unwrap();
    assert_eq!(ext, "png");
    assert_eq!(
        bytes,
        fs::read(root.resolve(&page.canonical_relpath).unwrap()).unwrap()
    );
    PASSTHROUGH_DECODES.with(|count| assert_eq!(count.get(), 0));
    let (lossless_pixels, bytes, ext) =
        page_buffer(page, &root, ExportFormat::Cbz, false, true).unwrap();
    assert_eq!(jpeg_pixels, lossless_pixels);
    assert_eq!(bytes, original);
    assert_eq!(ext, "jpg");
    PASSTHROUGH_DECODES.with(|count| assert_eq!(count.get(), 1));
}

#[test]
fn reg_zip_budget_bounds_headers_directory_and_seek_patches() {
    use crate::export::{BoundedZipWriter, zip_error, zip_io_error};
    use std::io::{Cursor, Seek, SeekFrom};
    let write_zip = |limit| -> colorizer_ir::ColorizerResult<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(BoundedZipWriter {
            inner: Cursor::new(Vec::new()),
            limit,
        });
        for name in ["page-00001.png", "page-00002.png", "ComicInfo.xml"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .map_err(zip_error)?;
            zip.write_all(b"tiny synthetic member")
                .map_err(zip_io_error)?;
        }
        Ok(zip.finish().map_err(zip_error)?.inner.into_inner())
    };
    let expected = write_zip(4096).unwrap();
    let size = expected.len() as u64;
    assert_eq!(write_zip(size).unwrap(), expected);
    for excess in [size - 1, 30] {
        assert!(matches!(
            write_zip(excess),
            Err(colorizer_ir::ColorizerError::BudgetExhausted(_))
        ));
    }
    let mut writer = BoundedZipWriter {
        inner: Cursor::new(Vec::new()),
        limit: 4,
    };
    writer.write_all(b"1234").unwrap();
    writer.seek(SeekFrom::Start(1)).unwrap();
    writer.write_all(b"X").unwrap();
    writer.seek(SeekFrom::End(0)).unwrap();
    assert!(writer.write_all(b"5").is_err());
    assert_eq!(writer.inner.into_inner(), b"1X34");

    let temp = tempfile::tempdir().unwrap();
    let (project, root) = chapter(temp.path(), 2);
    let existing = temp.path().join("existing.cbz");
    fs::write(&existing, b"keep previous delivery").unwrap();
    let spec = ExportSpec::new(ExportFormat::Cbz, &existing);
    crate::export::ZIP_TEST_LIMIT.with(|value| value.set(30));
    let failed = encode_fixture(&project, &root, &spec);
    crate::export::ZIP_TEST_LIMIT.with(|value| value.set(crate::images::MAX_INPUT));
    assert!(matches!(
        failed,
        Err(colorizer_ir::ColorizerError::BudgetExhausted(_))
    ));
    assert_eq!(fs::read(existing).unwrap(), b"keep previous delivery");
    assert!(!fs::read_dir(temp.path()).unwrap().any(|item| {
        item.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("colorizer-export-")
    }));
    let retry = ExportSpec::new(ExportFormat::Cbz, temp.path().join("retry.cbz"));
    assert!(
        encode_fixture(&project, &root, &retry)
            .unwrap()
            .lossless_verified
    );
}

// Exercise the actual 128 MiB boundary once per native matrix. Repeated legal
// ancillary chunks keep the fixture tiny in git and isolate byte vs pixel limits.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn approved_png_above_the_import_limit_round_trips_without_relaxing_input_limits() {
    use colorizer_ir::{Page, Sha256Digest};
    let temp = tempfile::tempdir().unwrap();
    let (mut project, root) = chapter(temp.path(), 1);
    let page = &mut project.pages[0];
    let canonical = root.resolve(&page.canonical_relpath).unwrap();
    let png = fs::read(&canonical).unwrap();
    let mut file = fs::File::create(&canonical).unwrap();
    file.write_all(&png[..33]).unwrap();
    let data = vec![0; 4 << 20];
    let mut crc = flate2::Crc::new();
    crc.update(b"teSt");
    crc.update(&data);
    for _ in 0..32 {
        file.write_all(&(data.len() as u32).to_be_bytes()).unwrap();
        file.write_all(b"teSt").unwrap();
        file.write_all(&data).unwrap();
        file.write_all(&crc.sum().to_be_bytes()).unwrap();
    }
    file.write_all(&png[33..]).unwrap();
    drop(file);
    let length = fs::metadata(&canonical).unwrap().len();
    assert!(length > Page::MAX_IMAGE_BYTES && length < Page::MAX_PNG_BYTES);
    page.canonical_sha256 = Sha256Digest::from_file(&canonical).unwrap();
    // The reviewed page must use its canonical file rather than the smaller source.
    page.exif_orientation = Some(2);
    let dest = temp.path().join("directory");
    let spec = ExportSpec::new(ExportFormat::PngDir, &dest);
    assert!(
        encode_fixture(&project, &root, &spec)
            .unwrap()
            .lossless_verified
    );
    assert_eq!(
        fs::metadata(dest.join("page-00001.png")).unwrap().len(),
        length
    );
    let other = WorkRoot::create(temp.path().join("input")).unwrap();
    assert!(
        import_project(
            &InputSpec::SingleImage(canonical.clone()),
            &ImportOptions::default(),
            &other
        )
        .is_err()
    );
    let page = &mut project.pages[0];
    fs::hard_link(
        &canonical,
        root.path().join(format!("rendered/{}.png", page.page_id)),
    )
    .unwrap();
    page.layer_rev = Some(1);
    page.rendered_rev = Some(1);
    page.review_rev = Some(1);
    let cbz = temp.path().join("large.cbz");
    let spec = ExportSpec::new(ExportFormat::Cbz, &cbz);
    assert!(
        encode_fixture(&project, &root, &spec)
            .unwrap()
            .lossless_verified
    );
    assert!(import_project(&InputSpec::Cbz(cbz), &ImportOptions::default(), &other).is_err());
    println!("Large 16-bit page verified at {length} bytes. Original import limits retained.");
}
