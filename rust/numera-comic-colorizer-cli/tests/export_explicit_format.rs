#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::WorkRoot;
use flow::Flow;

fn export_and_reimport(name: &str, format: &str, pdf: bool) {
    let f = Flow::new(0);
    assert_eq!(
        f.ok([
            "qa",
            "check",
            "--fail-on-defects",
            "--project",
            f.project_arg()
        ])[0]["passed"],
        true
    );
    f.review();
    let report = f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        name,
        "--format",
        format,
    ]);
    assert_eq!(report["page_count"], 1);
    assert_eq!(report["lossless_verified"], true);
    assert_eq!(report["format"], if pdf { "Pdf" } else { "Cbz" });
    let verified = f.ok([
        "qa",
        "package",
        "--project",
        f.project_arg(),
        "--package",
        name,
    ]);
    assert_eq!(verified["format"], report["format"]);
    assert_eq!(verified["lossless_verified"], true);
    let input = f.temp.path().join(name);
    assert!(input.is_file());
    let root = WorkRoot::create(f.temp.path().join("reimported")).unwrap();
    let spec = if pdf {
        InputSpec::Pdf(input)
    } else {
        InputSpec::Cbz(input)
    };
    let project = import_project(
        &spec,
        &ImportOptions {
            pdf_dpi: 72.0,
            ..ImportOptions::default()
        },
        &root,
    )
    .unwrap();
    let original = f.project();
    assert_eq!(project.pages.len(), original.pages.len());
    for (actual, expected) in project.pages.iter().zip(&original.pages) {
        let actual = image::open(root.resolve(&actual.canonical_relpath).unwrap())
            .unwrap()
            .into_rgba8();
        let expected = image::open(f.work.join(expected.canonical_relpath.as_str()))
            .unwrap()
            .into_rgba8();
        assert_eq!(actual, expected);
    }
}

#[test]
fn explicit_pdf_export_accepts_a_different_filename_extension() {
    export_and_reimport("delivery.data", "pdf", true);
}

#[test]
fn explicit_cbz_export_accepts_an_extensionless_filename() {
    export_and_reimport("delivery", "cbz", false);
}

#[test]
fn package_qa_reads_the_container_when_the_extension_names_the_other_format() {
    export_and_reimport("actually-cbz.pdf", "cbz", false);
    export_and_reimport("actually-pdf.cbz", "pdf", true);
}

#[test]
fn package_qa_rejects_unknown_bytes_and_truncated_containers() {
    let f = Flow::new(0);
    f.review();
    for (name, contents) in [
        ("unknown.data", b"not a delivery".as_slice()),
        ("short.cbz", b"PK\x03\x04"),
        ("short.pdf", b"%PDF-1.7\n"),
    ] {
        std::fs::write(f.temp.path().join(name), contents).unwrap();
        let output = support::run(
            f.temp.path(),
            [
                "qa",
                "package",
                "--project",
                f.project_arg(),
                "--package",
                name,
            ],
        );
        assert!(!output.status.success(), "{name}");
        let error: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["ok"], false);
    }
}
