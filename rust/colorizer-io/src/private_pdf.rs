use crate::{
    ExportFormat, ExportQuality, ExportSpec,
    export::write_pdf,
    images::MAX_INPUT,
    invalid,
    output_directory::{Directory, StagingDirectory},
    package::verify_at,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Project, RelativeWorkPath, Sha256Digest, WorkRoot,
    WorkspaceLock,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const PROOF_LABEL: &str = "PRIVATE PROOF - UNFINISHED";
// Draw over the image in its upright placement space without changing its samples.
pub(crate) const PROOF_MARKER: &[u8] = b"\n0.65 0 0 rg\n0 0.43 1 0.14 re f\n1 1 1 rg\nBT /Proof 0.055 Tf 0.025 0.48 Td (PRIVATE PROOF - UNFINISHED) Tj ET\nQ\n";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PrivatePdfProofReport {
    pub path: PathBuf,
    pub format: ExportFormat,
    pub page_count: usize,
    pub preview: bool,
    pub lossless_verified: bool,
    pub proof_sha256: Sha256Digest,
    pub source_project_sha256: Sha256Digest,
    pub cast_packet_sha256: Sha256Digest,
}

fn check_draft(
    root: &WorkRoot,
    project: &Project,
    lock: &WorkspaceLock,
) -> ColorizerResult<Sha256Digest> {
    let cast = colorizer_ir::cast::require_approval(root, project)?.ok_or_else(|| {
        ColorizerError::Conflict("private PDF proof requires current human cast approval".into())
    })?;
    for page in &project.pages {
        if page.review_rev.is_some() && !page.has_current_review() {
            return Err(ColorizerError::Conflict(format!(
                "stale review on {}",
                page.page_id
            )));
        }
        if page.rendered_rev.is_some() {
            colorizer_review::verify_render_evidence(project, root, page)?;
        }
    }
    if let Some((page, reason)) =
        colorizer_review::review_blockers_with_lock(project, root, lock)?.first_key_value()
    {
        return Err(ColorizerError::Conflict(format!(
            "stale review on {page}: {reason}"
        )));
    }
    Ok(cast)
}

/// Produce an explicitly unfinished, lossless private proof of the committed chapter.
pub fn export_private_pdf_proof(
    root: &WorkRoot,
    spec: &ExportSpec,
) -> ColorizerResult<PrivatePdfProofReport> {
    let leaf = spec
        .path
        .file_name()
        .filter(|name| {
            name.to_str()
                .is_some_and(|name| name.ends_with(".proof.pdf"))
        })
        .ok_or_else(|| invalid("private PDF proof destination must end in .proof.pdf"))?;
    if spec.format != ExportFormat::Pdf
        || spec.quality != ExportQuality::Lossless
        || !spec
            .path
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(leaf.as_encoded_bytes())
    {
        return Err(invalid(
            "private PDF proof requires an explicit lossless .proof.pdf file",
        ));
    }
    let parent_path = spec
        .path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = Directory::existing(parent_path)?;
    if parent.path().canonicalize()?.starts_with(root.path()) {
        return Err(invalid(
            "private PDF proof destination must be outside the work root",
        ));
    }
    if parent.path().join(leaf).symlink_metadata().is_ok() {
        return Err(ColorizerError::Conflict(
            "private PDF proof destination exists".into(),
        ));
    }
    let lock = root.lock()?;
    let project = colorizer_ir::load_project_unlocked(root)?;
    crate::archive::check_count(project.pages.len())?;
    let cast_packet_sha256 = check_draft(root, &project, &lock)?;
    let project_path = root.resolve(&RelativeWorkPath::new("project.json")?)?;
    let source_project_sha256 = Sha256Digest::from_bounded_file(&project_path, MAX_INPUT)?;
    let stage = StagingDirectory::new(&parent)?;
    let staged = stage.directory.path().join("payload");
    let bytes = write_pdf(&project, root, None, true)?;
    let expected_hash = Sha256Digest::from_bytes(&bytes);
    fs::write(&staged, bytes)?;
    let verification = verify_at(&project, root, &staged, ExportFormat::Pdf, true)?;
    let proof_sha256 = Sha256Digest::from_bounded_file(&staged, MAX_INPUT)?;
    if !verification.lossless_verified
        || proof_sha256 != expected_hash
        || colorizer_ir::load_project_unlocked(root)? != project
        || Sha256Digest::from_bounded_file(&project_path, MAX_INPUT)? != source_project_sha256
        || check_draft(root, &project, &lock)? != cast_packet_sha256
    {
        return Err(ColorizerError::Conflict(
            "private PDF proof inputs changed during export".into(),
        ));
    }
    stage.directory.ensure_attached()?;
    fs::hard_link(staged, parent.path().join(leaf))?;
    Ok(PrivatePdfProofReport {
        path: spec.path.clone(),
        format: ExportFormat::Pdf,
        page_count: project.pages.len(),
        preview: true,
        lossless_verified: false,
        proof_sha256,
        source_project_sha256,
        cast_packet_sha256,
    })
}
