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

#[test]
fn reg_output_anchors_refuse_changed_parent_or_os_prevents_move() {
    use crate::{ExportFormat, ImportOptions, InputSpec, import_project};
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("color.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([50, 180, 90]))
        .save(&input)
        .unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let unrelated = temp.path().join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::write(unrelated.join("sentinel"), b"preserve").unwrap();
    for format in [ExportFormat::PngDir, ExportFormat::Cbz, ExportFormat::Pdf] {
        let destination = temp.path().join(format!("out-{format:?}"));
        let renamed = temp.path().join(format!("moved-{format:?}"));
        fs::create_dir(&destination).unwrap();
        let mut moved = false;
        let spec = ExportSpec::new(format, destination.join("delivery"));
        let result = super::encode_final(&project, &root, &spec, || {
            if fs::rename(&destination, &renamed).is_ok() {
                moved = true;
                fs::create_dir(&destination)?;
                fs::write(destination.join("sentinel"), b"different directory")?;
            }
            Ok(())
        });
        if moved {
            assert!(result.is_err());
            assert!(!spec.path.exists());
            assert_eq!(
                fs::read(destination.join("sentinel")).unwrap(),
                b"different directory"
            );
            assert_eq!(fs::read_dir(&renamed).unwrap().count(), 0);
            super::encode_final(&project, &root, &spec, || Ok(())).unwrap();
        } else {
            assert!(result.is_ok());
            assert!(spec.path.exists());
        }
        assert_eq!(fs::read(unrelated.join("sentinel")).unwrap(), b"preserve");
        #[cfg(unix)]
        {
            let link = temp.path().join(format!("link-{format:?}"));
            std::os::unix::fs::symlink(&unrelated, &link).unwrap();
            let linked = ExportSpec::new(format, link.join("delivery"));
            assert!(super::encode_final(&project, &root, &linked, || Ok(())).is_err());
            assert!(!unrelated.join("delivery").exists());
        }
    }
}

#[test]
fn reg_private_pdf_marker_is_independently_verified_and_blocks_delivery() {
    use crate::{ExportFormat, ImportOptions, InputSpec, import_project, verify_package};
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("color.png");
    image::RgbImage::from_pixel(32, 24, image::Rgb([226, 51, 115]))
        .save(&input)
        .unwrap();
    let root = WorkRoot::create(temp.path().join("work")).unwrap();
    let project = import_project(
        &InputSpec::SingleImage(input),
        &ImportOptions::default(),
        &root,
    )
    .unwrap();
    let output = temp.path().join("changed-filename.pdf");
    let bytes = super::write_pdf(&project, &root, None, true).unwrap();
    assert!(
        bytes
            .windows(crate::private_pdf::PROOF_LABEL.len())
            .any(|window| window == crate::private_pdf::PROOF_LABEL.as_bytes())
    );
    std::fs::write(&output, bytes).unwrap();
    let proof =
        crate::package::verify_at(&project, &root, &output, ExportFormat::Pdf, true).unwrap();
    assert!(proof.preview && proof.lossless_verified);
    assert!(verify_package(&project, &root, &output).is_err());
}
