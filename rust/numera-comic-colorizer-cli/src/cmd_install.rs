use crate::{
    cli::InstallFormat,
    files::{invalid, value},
};
use colorizer_install::{
    InstallMode, OWNERSHIP_MANIFEST, PluginFormat, apply_install, apply_uninstall, apply_update,
    plan_install,
};
use colorizer_ir::ColorizerResult;
use serde::Deserialize;
use std::path::Path;

pub(crate) fn run(
    source: &Path,
    target: &Path,
    format: InstallFormat,
    update: bool,
    overwrite: bool,
) -> ColorizerResult<serde_json::Value> {
    let mode = if update {
        InstallMode::Update
    } else {
        InstallMode::Install
    };
    let plan = plan_install(source, target, format.into(), mode, None, overwrite)
        .map_err(|e| invalid(e.to_string()))?;
    value(
        if update {
            apply_update(&plan)
        } else {
            apply_install(&plan)
        }
        .map_err(|e| invalid(e.to_string()))?,
    )
}
pub(crate) fn uninstall(target: &Path) -> ColorizerResult<serde_json::Value> {
    #[derive(Deserialize)]
    struct Manifest {
        format: PluginFormat,
    }
    let manifest: Manifest = crate::files::read(&target.join(OWNERSHIP_MANIFEST))?;
    let plan = plan_install(
        target,
        target,
        manifest.format,
        InstallMode::Uninstall,
        None,
        false,
    )
    .map_err(|e| invalid(e.to_string()))?;
    value(apply_uninstall(&plan).map_err(|e| invalid(e.to_string()))?)
}
