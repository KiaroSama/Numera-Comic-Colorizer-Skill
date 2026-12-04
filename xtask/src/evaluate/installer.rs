use super::require;
use crate::{Result, verify};
use colorizer_install::{PluginFormat, install_to_temporary_target};
use std::{fs, path::Path};

pub(super) fn verify_in_isolation(root: &Path) -> Result<String> {
    let temp = tempfile::tempdir()?;
    let skills = verify::SKILL_FILES
        .map(|path| fs::read(root.join(path)))
        .into_iter()
        .collect::<std::io::Result<Vec<_>>>()?;
    for (index, format) in [
        PluginFormat::AgentPlugins,
        PluginFormat::ClaudeCode,
        PluginFormat::Codex,
        PluginFormat::Cursor,
        PluginFormat::Antigravity,
    ]
    .into_iter()
    .enumerate()
    {
        let parent = temp.path().join(format!("host café {index}"));
        fs::create_dir(&parent)?;
        let marker = "skills/revayat-comic/SKILL.md";
        let target = install_to_temporary_target(root, &parent, format, |target| {
            fs::create_dir_all(target.join("skills/revayat-comic"))?;
            fs::write(target.join(marker), b"separately owned")
        })?;
        for (path, expected) in verify::SKILL_FILES.into_iter().zip(&skills) {
            require(
                &fs::read(target.path().join(path))? == expected,
                "installed skill differs from the packaged skill",
            )?;
        }
        require(
            fs::read(target.path().join(marker))? == b"separately owned",
            "installer changed unrelated plugin",
        )?;
        target.close()?;
    }
    temp.close()?;
    Ok(
        "Installed both skills through all five formats in Unicode paths and verified unrelated plugin bytes."
            .into(),
    )
}
