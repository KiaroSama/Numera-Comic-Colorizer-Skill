use crate::{
    cli::{InstallDestination, InstallFormat, SkillClient},
    files::{invalid, value},
};
use colorizer_install::{
    InstallMode, PluginFormat, apply_install, apply_uninstall, apply_update, plan_install,
    plan_uninstall, preview_install,
};
use colorizer_ir::ColorizerResult;
use std::path::{Path, PathBuf};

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
                .map_err(|e| invalid(e.to_string()))?,
        );
    }
    let plan = plan_install(source, &target, format, mode, None, overwrite)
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
            .map_err(|e| invalid(e.to_string()))?,
        );
    }
    let plan = plan_uninstall(&target).map_err(|e| invalid(e.to_string()))?;
    if expected.is_some_and(|format| format != plan.format()) {
        return Err(invalid(
            "the selected directory contains a different plugin format",
        ));
    }
    value(apply_uninstall(&plan).map_err(|e| invalid(e.to_string()))?)
}
