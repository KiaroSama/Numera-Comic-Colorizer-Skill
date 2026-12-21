//! Transactional, ownership-checked installation of local skill packages.
#![forbid(unsafe_code)]

mod apply;
mod error;
mod inventory;
mod transaction;
mod types;

#[cfg(feature = "verification")]
pub use apply::install_to_temporary_target;
pub use apply::{
    apply_install, apply_uninstall, apply_update, default_install_path, plan_install,
    plan_uninstall, preview_install,
};
pub use error::{InstallError, InstallResult};
#[cfg(feature = "verification")]
pub use inventory::verify_package_links;
#[cfg(feature = "verification")]
pub use transaction::verify_update_recovery;
pub use types::{
    InstallConflict, InstallMode, InstallPlan, InstallPreview, InstallReceipt, OWNERSHIP_MANIFEST,
    OWNERSHIP_MARKER, OwnedFileRecord, OwnershipManifest, PluginFormat,
};
