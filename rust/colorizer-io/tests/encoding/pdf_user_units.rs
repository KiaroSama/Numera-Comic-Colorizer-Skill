use super::encode_fixture;
use crate::{ExportFormat, ExportSpec, ImportOptions, InputSpec, import_project, verify_package};
use colorizer_ir::{ColorizerError, PDF_GEOMETRY_VERSION, WorkRoot};
use lopdf::{Document, Object};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
use std::{fs, path::Path};

fn source_pdf(path: &Path, units: &[f32], cropped: bool, rotation: i32) {
    let mut pdf = Pdf::new();
    let [catalog, tree] = [1, 2].map(Ref::new);
    let pages: Vec<_> = (0..units.len())
        .map(|i| Ref::new(3 + i as i32 * 2))
        .collect();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree)
        .kids(pages.iter().copied())
        .count(pages.len() as i32);
    for (&unit, page) in units.iter().zip(pages) {
        let content = Ref::new(page.get() + 1);
        let mut node = pdf.page(page);
        node.parent(tree)
            .media_box(Rect::new(-18.0, 9.0, 126.0, 225.0))
            .rotate(rotation)
            .contents(content)
            .pair(Name(b"UserUnit"), unit);
        if cropped {
            node.crop_box(Rect::new(0.0, 36.0, 72.0, 144.0));
        }
        node.resources().finish();
        node.finish();
        let mut art = Content::new();
        art.set_fill_rgb(0.0, 0.0, 1.0)
            .rect(-18.0, 9.0, 144.0, 216.0)
            .fill_nonzero()
            .set_fill_rgb(1.0, 0.0, 0.0)
            .rect(0.0, 36.0, 18.0, 18.0)
            .fill_nonzero();
        pdf.stream(content, &art.finish());
    }
    fs::write(path, pdf.finish()).unwrap();
}

fn replace_user_unit(path: &Path, value: Object, indirect: bool) {
    let mut doc = Document::load(path).unwrap();
    let page = doc.page_iter().next().unwrap();
    let value = if indirect {
        Object::Reference(doc.add_object(value))
    } else {
        value
    };
    doc.get_dictionary_mut(page).unwrap().set("UserUnit", value);
    doc.save(path).unwrap();
}

fn assert_rejected_without_import(input: &Path, root: &WorkRoot) {
    let error = import_project(
        &InputSpec::Pdf(input.to_owned()),
        &ImportOptions::default(),
        root,
    )
    .expect_err("invalid UserUnit must not create a project");
    assert!(
        matches!(error, ColorizerError::Validation(_)),
        "unexpected rejection: {error}"
    );
    assert!(!root.path().join("project.json").exists());
    assert_eq!(
        fs::read_dir(root.path().join("originals")).unwrap().count(),
        0
    );
}

#[test]
fn indirect_integer_and_null_user_units_follow_pdf_number_semantics() {
    let temp = tempfile::tempdir().unwrap();
    for (name, value, indirect, unit) in [
        ("indirect-real", Object::Real(2.0), true, 2.0),
        ("integer", Object::Integer(2), false, 2.0),
        ("null", Object::Null, false, 1.0),
        ("indirect-null", Object::Null, true, 1.0),
    ] {
        let input = temp.path().join(format!("{name}.pdf"));
        source_pdf(&input, &[1.0], false, 0);
        replace_user_unit(&input, value, indirect);
        let root = WorkRoot::create(temp.path().join(name)).unwrap();
        let project = import_project(
            &InputSpec::Pdf(input),
            &ImportOptions {
                pdf_dpi: 72.0,
                ..ImportOptions::default()
            },
            &root,
        )
        .unwrap();
        let page = &project.pages[0];
        assert_eq!(
            (page.width, page.height),
            ((144.0 * unit) as u32, (216.0 * unit) as u32)
        );
        assert_eq!(
            page.pdf_transform.as_ref().unwrap().media_box,
            [-18.0, 9.0, 126.0, 225.0].map(|v| v * unit)
        );
    }
}

#[test]
fn malformed_and_nonfinite_user_units_leave_no_partial_import() {
    let temp = tempfile::tempdir().unwrap();
    for (name, value) in [
        ("boolean", Object::Boolean(true)),
        ("string", Object::string_literal("2")),
        ("dangling-reference", Object::Reference((99_999, 0))),
        ("nan", Object::Real(f64::NAN)),
        ("positive-infinity", Object::Real(f64::INFINITY)),
        ("negative-infinity", Object::Real(f64::NEG_INFINITY)),
        ("geometry-overflow", Object::Real(f64::from(f32::MAX))),
    ] {
        let input = temp.path().join(format!("{name}.pdf"));
        source_pdf(&input, &[1.0], false, 0);
        // NaN and infinity have no legal PDF spelling; strict parsing must reject them.
        replace_user_unit(&input, value, false);
        let root = WorkRoot::create(temp.path().join(name)).unwrap();
        assert_rejected_without_import(&input, &root);
    }
}

#[test]
fn numeric_user_unit_overflow_is_rejected_after_parsing() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("overflow.pdf");
    source_pdf(&input, &[1.0], false, 0);
    // This is a valid PDF real outside the representable project geometry range.
    let oversized = f64::from(f32::MAX) * 2.0;
    replace_user_unit(&input, Object::Real(oversized), false);
    let doc = Document::load(&input).unwrap();
    let page = doc.page_iter().next().unwrap();
    let parsed = doc.get_dictionary(page).unwrap().get(b"UserUnit").unwrap();
    assert_eq!(parsed.as_float_f64().unwrap(), oversized);
    assert!(parsed.as_float().unwrap().is_infinite());
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    assert_rejected_without_import(&input, &root);
}

#[test]
fn per_page_pdf_user_units_preserve_physical_size_crop_and_rotation() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    for (case, (cropped, rotation)) in [(false, 0), (true, 90), (true, 180), (true, 270)]
        .into_iter()
        .enumerate()
    {
        source_pdf(&input, &[2.0, 0.5], cropped, rotation);
        let root = WorkRoot::create(temp.path().join(format!("work-{case}"))).unwrap();
        let options = ImportOptions {
            pdf_dpi: 72.0,
            ..ImportOptions::default()
        };
        let project = import_project(&InputSpec::Pdf(input.clone()), &options, &root).unwrap();
        for (page, unit) in project.pages.iter().zip([2.0, 0.5]) {
            let (w, h) = if cropped {
                (72.0, 108.0)
            } else {
                (144.0, 216.0)
            };
            let dimensions = if rotation % 180 == 90 { (h, w) } else { (w, h) };
            assert_eq!(
                (page.width, page.height),
                ((dimensions.0 * unit) as u32, (dimensions.1 * unit) as u32)
            );
            let geometry = page.pdf_transform.as_ref().unwrap();
            assert_eq!(geometry.geometry_version, PDF_GEOMETRY_VERSION);
            assert_eq!(
                geometry.media_box,
                [-18.0, 9.0, 126.0, 225.0].map(|v| v * unit)
            );
            assert_eq!(
                geometry.crop_box,
                cropped.then(|| [0.0, 36.0, 72.0, 144.0].map(|v| v * unit))
            );
            assert_eq!(geometry.rotation_deg, rotation as u16);
            assert_eq!((geometry.scale_x, geometry.scale_y), (1.0, 1.0));
        }
        let output = temp.path().join(format!("output-{case}.pdf"));
        let spec = ExportSpec::new(ExportFormat::Pdf, &output);
        assert!(
            encode_fixture(&project, &root, &spec)
                .unwrap()
                .lossless_verified
        );
        assert!(
            verify_package(&project, &root, &output)
                .unwrap()
                .lossless_verified
        );
        let doc = Document::load(&output).unwrap();
        for id in doc.page_iter() {
            assert!(!doc.get_dictionary(id).unwrap().has(b"UserUnit"));
        }
        let again = WorkRoot::create(temp.path().join(format!("again-{case}"))).unwrap();
        let copy = import_project(&InputSpec::Pdf(output), &options, &again).unwrap();
        for (a, b) in project.pages.iter().zip(&copy.pages) {
            assert_eq!(a.pdf_transform, b.pdf_transform);
            let before = image::open(root.resolve(&a.canonical_relpath).unwrap())
                .unwrap()
                .to_rgba8();
            let after = image::open(again.resolve(&b.canonical_relpath).unwrap())
                .unwrap()
                .to_rgba8();
            assert_eq!(before, after);
        }
    }
}

#[test]
fn invalid_pdf_user_units_fail_without_a_partial_project() {
    let temp = tempfile::tempdir().unwrap();
    for (i, unit) in [0.0, -2.0].into_iter().enumerate() {
        let input = temp.path().join(format!("invalid-{i}.pdf"));
        source_pdf(&input, &[unit], false, 0);
        let root = WorkRoot::create(temp.path().join(format!("work-{i}"))).unwrap();
        let error =
            import_project(&InputSpec::Pdf(input), &ImportOptions::default(), &root).unwrap_err();
        assert!(error.to_string().contains("UserUnit"), "{error}");
        assert!(!root.path().join("project.json").exists());
        assert_eq!(
            fs::read_dir(root.path().join("originals")).unwrap().count(),
            0
        );
    }
}

#[test]
fn pdf_user_units_count_toward_the_raster_budget() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, &[2.0], false, 0);
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let result = import_project(
        &InputSpec::Pdf(input),
        &ImportOptions {
            pdf_dpi: 72.0,
            max_pixels_per_page: 40_000,
            ..ImportOptions::default()
        },
        &root,
    );
    assert!(
        matches!(result, Err(ColorizerError::BudgetExhausted(_))),
        "{result:?}"
    );
    assert!(!root.path().join("project.json").exists());
}

#[test]
fn reg_legacy_pdf_parse_uses_one_document_per_pass_and_no_current_parses() {
    use crate::pdf::{LEGACY_PARSE_COUNT, export_transforms};
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, &[1.0, 1.0, 1.0], true, 90);
    let mut pdf = lopdf::Document::load(&input).unwrap();
    let second = pdf.page_iter().nth(1).unwrap();
    pdf.get_dictionary_mut(second).unwrap().set("Rotate", 180);
    pdf.get_dictionary_mut(second)
        .unwrap()
        .set("CropBox", vec![12.into(), 36.into(), 72.into(), 144.into()]);
    pdf.save(&input).unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let mut project =
        import_project(&InputSpec::Pdf(input), &ImportOptions::default(), &root).unwrap();
    LEGACY_PARSE_COUNT.with(|count| count.set(0));
    let current = export_transforms(&root, &project).unwrap();
    LEGACY_PARSE_COUNT.with(|count| assert_eq!(count.get(), 0));
    for page in &mut project.pages {
        page.pdf_transform.as_mut().unwrap().geometry_version = 2;
    }
    let legacy = export_transforms(&root, &project).unwrap();
    LEGACY_PARSE_COUNT.with(|count| assert_eq!(count.get(), 1));
    for (mut expected, actual) in current.into_iter().zip(&legacy) {
        expected.geometry_version = 2;
        assert_eq!(&expected, actual);
    }
    assert_eq!(export_transforms(&root, &project).unwrap(), legacy);
    LEGACY_PARSE_COUNT.with(|count| assert_eq!(count.get(), 2));
    let last = project
        .pages
        .last_mut()
        .unwrap()
        .pdf_transform
        .as_mut()
        .unwrap();
    last.rotation_deg = 0;
    assert!(export_transforms(&root, &project).is_err());
    let file = root.resolve(&project.pages[0].original_relpath).unwrap();
    fs::write(file, b"changed source").unwrap();
    assert!(matches!(
        export_transforms(&root, &project),
        Err(ColorizerError::DigestMismatch(_))
    ));
}

#[test]
fn legacy_pdf_user_units_cannot_be_exported_or_verified_with_unscaled_geometry() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, &[2.0], true, 90);
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let mut project =
        import_project(&InputSpec::Pdf(input), &ImportOptions::default(), &root).unwrap();
    let output = temp.path().join("approved.pdf");
    encode_fixture(
        &project,
        &root,
        &ExportSpec::new(ExportFormat::Pdf, &output),
    )
    .unwrap();
    let geometry = project.pages[0].pdf_transform.as_mut().unwrap();
    geometry.geometry_version = 2;
    geometry.media_box = [-18.0, 9.0, 126.0, 225.0];
    geometry.crop_box = Some([0.0, 36.0, 72.0, 144.0]);
    let blocked = temp.path().join("blocked.pdf");
    for error in [
        encode_fixture(
            &project,
            &root,
            &ExportSpec::new(ExportFormat::Pdf, &blocked),
        )
        .unwrap_err(),
        verify_package(&project, &root, &output).unwrap_err(),
    ] {
        assert!(error.to_string().contains("reimport"), "{error}");
    }
    assert!(!blocked.exists());
}

#[test]
fn version_two_pdf_projects_with_default_units_keep_exporting() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.pdf");
    source_pdf(&input, &[1.0], true, 90);
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let mut project =
        import_project(&InputSpec::Pdf(input), &ImportOptions::default(), &root).unwrap();
    project.pages[0]
        .pdf_transform
        .as_mut()
        .unwrap()
        .geometry_version = 2;
    let output = temp.path().join("legacy-compatible.pdf");
    let spec = ExportSpec::new(ExportFormat::Pdf, &output);
    assert!(
        encode_fixture(&project, &root, &spec)
            .unwrap()
            .lossless_verified
    );
    assert!(
        verify_package(&project, &root, &output)
            .unwrap()
            .lossless_verified
    );
}
