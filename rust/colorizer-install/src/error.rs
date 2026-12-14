use std::path::PathBuf;

use crate::InstallConflict;

pub type InstallResult<T> = Result<T, InstallError>;

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("unsafe installer path: {0}")]
    UnsafePath(PathBuf),
    #[error("invalid installation state: {0}")]
    Invalid(&'static str),
    #[error("missing required installation asset: {0}")]
    MissingAsset(String),
    #[error("{document} refers to a missing bundled document: {destination}")]
    MissingGuide {
        document: String,
        destination: String,
    },
    #[error("installation conflicts: {0:?}")]
    Conflicts(Vec<InstallConflict>),
    #[error("another installer is using this directory")]
    Busy,
    #[error("cannot create a hard link on the installation target: {0}")]
    HardLink(#[source] std::io::Error),
    #[error("file changed while processing the installation: {0}")]
    Changed(PathBuf),
    #[error(
        "installation failed ({cause}); rollback stopped ({rollback}); recovery files were kept"
    )]
    Rollback {
        cause: Box<Self>,
        rollback: Box<Self>,
    },
    #[error("installation finished, but cleaning its transaction files failed: {0}")]
    Cleanup(#[source] std::io::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("could not format installation receipt time: {0}")]
    Timestamp(#[source] time::error::Format),
}
