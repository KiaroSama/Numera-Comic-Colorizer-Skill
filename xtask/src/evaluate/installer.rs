use super::require;
use crate::{Result, verify};
use std::{fs, path::Path, process::Command};

const STATE_ENV: &str = if cfg!(windows) {
    "LOCALAPPDATA"
} else {
    "XDG_STATE_HOME"
};

pub(super) fn verify_in_isolation(root: &Path) -> Result<String> {
    let temporary = tempfile::tempdir()?;
    let scratch = std::path::absolute(temporary.path())?;
    let child = Command::new(std::env::current_exe()?)
        .arg("evaluate-installer")
        .arg("--")
        .arg(root)
        .arg(&scratch)
        .env(STATE_ENV, &scratch)
        .output()?;
    if !child.status.success() {
        return Err(format!(
            "installer fixture exited with {}: {}",
            child.status,
            String::from_utf8_lossy(&child.stderr).trim(),
        )
        .into());
    }
    temporary.close()?;
    Ok(
        "Installed both skills through all five formats in Unicode paths and verified unrelated plugin bytes."
            .into(),
    )
}

pub(crate) fn run(root: &Path, scratch: &Path) -> Result<()> {
    use colorizer_install::{InstallMode, PluginFormat, apply_install, plan_install};
    require(
        std::env::var_os(STATE_ENV).as_deref() == Some(scratch.as_os_str()),
        "installer fixture requires the supplied isolated state directory",
    )?;
    let temp = tempfile::tempdir_in(scratch)?;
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
        let target = temp.path().join(format!("host café {index}"));
        fs::create_dir_all(target.join("skills/revayat-comic"))?;
        let marker = target.join("skills/revayat-comic/SKILL.md");
        fs::write(&marker, b"separately owned")?;
        let plan = plan_install(root, &target, format, InstallMode::Install, None, false)?;
        apply_install(&plan)?;
        for (path, expected) in verify::SKILL_FILES.into_iter().zip(&skills) {
            require(
                &fs::read(target.join(path))? == expected,
                "installed skill differs from the packaged skill",
            )?;
        }
        require(
            fs::read(&marker)? == b"separately owned",
            "installer changed unrelated plugin",
        )?;
    }
    temp.close()?;
    Ok(())
}
