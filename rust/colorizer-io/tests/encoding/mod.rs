use crate::{ExportSpec, PackageReport};
use colorizer_ir::{ColorizerResult, Project, WorkRoot};

mod audit_packaging_io;
mod delivery;
mod import_export;
mod pdf_crop_and_metadata;
mod pdf_icc_profile;
mod pdf_jpeg;
mod pdf_user_units;
#[path = "../support/rar.rs"]
mod rar;

// Exercise the encoder against in-memory original and legacy PDF records independently
// of the review workflow. Public callers always pass through PublicationApproval.
fn encode_fixture(
    project: &Project,
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PackageReport> {
    super::encode_final(project, root, spec, || Ok(()))
}

#[test]
fn expired_approval_leaves_the_destination_empty() {
    use crate::{ExportFormat, ImportOptions, InputSpec, import_project};
    use colorizer_ir::ColorizerError;
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("color.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([50, 180, 90]))
        .save(&input)
        .unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let destination = temp.path().join("output");
    std::fs::create_dir(&destination).unwrap();
    for format in [ExportFormat::PngDir, ExportFormat::Cbz, ExportFormat::Pdf] {
        let spec = ExportSpec::new(format, destination.join("delivery"));
        let error = super::encode_final(&project, &root, &spec, || {
            Err(ColorizerError::Conflict("approval expired".into()))
        })
        .unwrap_err();
        assert!(
            matches!(error, ColorizerError::Conflict(message) if message == "approval expired")
        );
        assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
    }
}
