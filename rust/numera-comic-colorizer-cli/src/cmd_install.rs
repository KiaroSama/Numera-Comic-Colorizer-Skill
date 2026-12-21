use crate::{
    cli::{InstallDestination, InstallFormat, SkillClient},
    files::{invalid, value},
};
use colorizer_install::{
    InstallError, InstallMode, PluginFormat, apply_install, apply_uninstall, apply_update,
    plan_install, plan_uninstall, preview_install,
};
use colorizer_ir::{ColorizerError, ColorizerResult};
use std::path::{Path, PathBuf};

fn installer_error(error: InstallError) -> ColorizerError {
    let reason = match error {
        InstallError::Busy => "busy",
        InstallError::Changed(_) => "changed",
        InstallError::Conflicts(_) => "conflict",
        InstallError::HardLink(_) => "unsupported_links",
        InstallError::Rollback { .. } => "rollback",
        InstallError::Cleanup(_) => "cleanup",
        InstallError::UnsafePath(_) => "unsafe_path",
        InstallError::Invalid(_) => "invalid",
        InstallError::MissingAsset(_) | InstallError::MissingGuide { .. } => "missing_asset",
        InstallError::Io(_) => "io",
        InstallError::Json(_) => "json",
        InstallError::Timestamp(_) => "timestamp",
    };
    ColorizerError::InstallerValidation {
        reason,
        message: error.to_string(),
    }
}

impl SkillClient {
    fn skills(self) -> &'static str {
        match self {
            Self::Claude => ".claude/skills",
            Self::Codex | Self::Antigravity | Self::Pi | Self::Gemini => ".agents/skills",
            Self::Cursor => ".cursor/skills",
            Self::Kiro => ".kiro/skills",
            Self::Cline => ".cline/skills",
            Self::Hermes => ".hermes/skills",
            Self::OpenCode => ".opencode/skills",
            Self::Copilot | Self::VsCode => ".github/skills",
            Self::OpenClaw => "skills",
            Self::Qwen => ".qwen/skills",
            Self::GrokBuild => ".grok/skills",
        }
    }
}

impl InstallDestination {
    fn resolve(
        &self,
        format: Option<InstallFormat>,
    ) -> ColorizerResult<(PathBuf, Option<PluginFormat>)> {
        let standalone = Some(PluginFormat::DirectSkills);
        match (
            &self.target,
            &self.project,
            self.client,
            &self.skills_dir,
            format,
        ) {
            (Some(root), None, None, None, f) if !root.as_os_str().is_empty() => {
                Ok((root.clone(), f.map(Into::into)))
            }
            (None, Some(project), Some(client), None, None) if !project.as_os_str().is_empty() => {
                Ok((project.join(client.skills()), standalone))
            }
            (None, None, None, Some(dir), None) if !dir.as_os_str().is_empty() => {
                Ok((dir.clone(), standalone))
            }
            _ => Err(invalid(
                "select one nonempty --target, --project with --client, or --skills-dir",
            )),
        }
    }
}

pub(crate) fn run(
    source: &Path,
    destination: InstallDestination,
    format: Option<InstallFormat>,
    update: bool,
    overwrite: bool,
) -> ColorizerResult<serde_json::Value> {
    let mode = if update {
        InstallMode::Update
    } else {
        InstallMode::Install
    };
    let (target, format) = destination.resolve(format)?;
    let format =
        format.ok_or_else(|| invalid("--target requires --format for install or update"))?;
    if destination.preview {
        return value(
            preview_install(source, &target, Some(format), mode, overwrite)
                .map_err(installer_error)?,
        );
    }
    let plan =
        plan_install(source, &target, format, mode, None, overwrite).map_err(installer_error)?;
    value(
        if update {
            apply_update(&plan)
        } else {
            apply_install(&plan)
        }
        .map_err(installer_error)?,
    )
}

pub(crate) fn uninstall(destination: InstallDestination) -> ColorizerResult<serde_json::Value> {
    let (target, expected) = destination.resolve(None)?;
    if destination.preview {
        return value(
            preview_install(
                Path::new("."),
                &target,
                expected,
                InstallMode::Uninstall,
                false,
            )
            .map_err(installer_error)?,
        );
    }
    let plan = plan_uninstall(&target).map_err(installer_error)?;
    if expected.is_some_and(|format| format != plan.format()) {
        return Err(invalid(
            "the selected directory contains a different plugin format",
        ));
    }
    value(apply_uninstall(&plan).map_err(installer_error)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reg_install_errors_nested_rollback_and_unsupported_links_have_stable_reasons() {
        let error = InstallError::Rollback {
            cause: Box::new(InstallError::Busy),
            rollback: Box::new(InstallError::Changed(PathBuf::from("asset"))),
        };
        let message = format!("validation failed: {error}");
        let mapped = installer_error(error);
        assert_eq!(mapped.code(), "VALIDATION");
        assert_eq!(mapped.installer_reason(), Some("rollback"));
        assert_eq!(mapped.to_string(), message);
        let linked = installer_error(InstallError::HardLink(std::io::Error::other("unsupported")));
        assert_eq!(linked.installer_reason(), Some("unsupported_links"));
    }
}
