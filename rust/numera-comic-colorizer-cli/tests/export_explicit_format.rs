#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_io::{ImportOptions, InputSpec, import_project};
use colorizer_ir::WorkRoot;
use flow::Flow;

fn export_and_reimport_with_typed_input(name: &str, format: &str, pdf: bool) {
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
    let cli = support::run(
        f.temp.path(),
        ["import", name, "--out", "cli-import", "--pdf-dpi", "72"],
    );
    let matching = name.ends_with(&format!(".{format}"));
    assert_eq!(cli.status.success(), matching, "{name}: {cli:?}");
    assert_eq!(
        f.temp.path().join("cli-import/work/project.json").is_file(),
        matching
    );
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
fn reg_format_reimport_custom_pdf_and_conventional_pdf() {
    export_and_reimport_with_typed_input("delivery.data", "pdf", true);
    export_and_reimport_with_typed_input("delivery.pdf", "pdf", true);
}

#[test]
fn reg_format_reimport_extensionless_and_conventional_cbz() {
    export_and_reimport_with_typed_input("delivery", "cbz", false);
    export_and_reimport_with_typed_input("delivery.cbz", "cbz", false);
}

#[test]
fn reg_format_reimport_package_qa_reads_bytes_but_cli_import_uses_suffix() {
    export_and_reimport_with_typed_input("actually-cbz.pdf", "cbz", false);
    export_and_reimport_with_typed_input("actually-pdf.cbz", "pdf", true);
}

#[test]
fn reg_package_type_rejects_unknown_bytes_truncated_and_missing_containers() {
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
    let missing = support::run(
        f.temp.path(),
        [
            "qa",
            "package",
            "--project",
            f.project_arg(),
            "--package",
            "missing.pdf",
        ],
    );
    assert!(!missing.status.success());
    assert!(
        WorkRoot::open(f.work.parent().unwrap())
            .unwrap()
            .lock()
            .is_ok()
    );
}

#[cfg(unix)]
#[test]
fn reg_package_type_rejects_fifo_without_holding_publication_lock() {
    use std::{process::Command, time::Duration};
    let f = Flow::new(0);
    f.review();
    let fifo = f.temp.path().join("blocked.pdf");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    for package in ["blocked.pdf", "missing.cbz"] {
        let result = support::run_with_timeout(
            f.temp.path(),
            [
                "qa",
                "package",
                "--project",
                f.project_arg(),
                "--package",
                package,
            ],
            Duration::from_secs(10),
        );
        assert!(!result.status.success());
        let error: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(error["ok"], false);
        assert!(
            WorkRoot::open(f.work.parent().unwrap())
                .unwrap()
                .lock()
                .is_ok()
        );
    }
}

#[test]
fn reg_legacy_pdf_message_guides_restore_or_reimport_from_public_commands() {
    use std::fs;
    let source = Flow::new(0);
    source.review();
    source.ok([
        "export",
        "--project",
        source.project_arg(),
        "--out",
        "source.pdf",
    ]);
    let temp = tempfile::tempdir().unwrap();
    support::ok(
        temp.path(),
        [
            "import",
            source.temp.path().join("source.pdf").to_str().unwrap(),
            "--out",
            "Story 色",
            "--pdf-dpi",
            "72",
        ],
    );
    let f = Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    let mut project = f.project();
    project.pages[0]
        .pdf_transform
        .as_mut()
        .unwrap()
        .geometry_version = 2;
    flow::write(f.work.join("project.json"), &project);
    f.review();
    f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        "existing.pdf",
    ]);
    let original = f.work.join(project.pages[0].original_relpath.as_str());
    let saved = fs::read(&original).unwrap();
    let existing = f.temp.path().join("existing.pdf");
    let delivery = fs::read(&existing).unwrap();
    fs::remove_file(&original).unwrap();
    for directory in [false, true] {
        if directory {
            fs::create_dir(&original).unwrap();
        }
        let output = support::run(
            f.temp.path(),
            [
                "export",
                "--project",
                f.project_arg(),
                "--out",
                "blocked.pdf",
            ],
        );
        let verify = support::run(
            f.temp.path(),
            [
                "qa",
                "package",
                "--project",
                f.project_arg(),
                "--package",
                "existing.pdf",
            ],
        );
        for result in [output, verify] {
            assert!(!result.status.success());
            let body = String::from_utf8(result.stdout).unwrap();
            assert!(
                body.contains("retained original PDF") && body.contains("reimport"),
                "{body}"
            );
        }
        assert_eq!(fs::read(&existing).unwrap(), delivery);
        assert!(!f.temp.path().join("blocked.pdf").exists());
    }
    fs::remove_dir(&original).unwrap();
    fs::write(&original, saved).unwrap();
    f.ok([
        "export",
        "--project",
        f.project_arg(),
        "--out",
        "restored.pdf",
    ]);
    f.ok([
        "qa",
        "package",
        "--project",
        f.project_arg(),
        "--package",
        "existing.pdf",
    ]);
}
