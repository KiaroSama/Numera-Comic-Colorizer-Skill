use crate::{
    cli::InstallFormat,
    files::{invalid, value},
};
use colorizer_install::{
    InstallMode, apply_install, apply_uninstall, apply_update, plan_install, plan_uninstall,
};
use colorizer_ir::ColorizerResult;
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
    let plan = plan_uninstall(target).map_err(|e| invalid(e.to_string()))?;
    value(apply_uninstall(&plan).map_err(|e| invalid(e.to_string()))?)
}
