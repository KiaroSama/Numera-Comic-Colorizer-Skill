use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const OWNERSHIP_MARKER: &str = "numera-comic-colorizer";
pub const OWNERSHIP_MANIFEST: &str = ".numera-comic-colorizer-install.json";
pub(crate) const TRANSACTION_DIR: &str = ".numera-comic-colorizer-transaction";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    AgentPlugins,
    AgentBundle,
    ClaudeCode,
    Codex,
    Cursor,
    Antigravity,
    Copilot,
    Devin,
    Hermes,
    Kimi,
    Kiro,
    Muse,
    Gemini,
    Qwen,
    Pi,
    OpenCode,
    OpenCodeConfig,
    SkillsOnly,
    DirectSkills,
    PortableBinary,
}

impl PluginFormat {
    /// Supported installation layouts for the pair of bundled skills.
    pub const SKILL_FORMATS: [Self; 18] = [
        Self::AgentPlugins,
        Self::AgentBundle,
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::Antigravity,
        Self::Copilot,
        Self::Devin,
        Self::Hermes,
        Self::Kimi,
        Self::Kiro,
        Self::Muse,
        Self::Gemini,
        Self::Qwen,
        Self::Pi,
        Self::OpenCode,
        Self::OpenCodeConfig,
        Self::SkillsOnly,
    ];

    pub(crate) fn entry_points(self) -> &'static [&'static str] {
        match self {
            Self::AgentPlugins => &["plugin.json", ".agents/plugins/marketplace.json"],
            Self::AgentBundle => &["plugin.json"],
            Self::ClaudeCode => &[
                ".claude-plugin/plugin.json",
                ".claude-plugin/marketplace.json",
            ],
            Self::Codex => &[".codex-plugin/plugin.json"],
            Self::Cursor => &[
                ".cursor-plugin/plugin.json",
                ".cursor-plugin/marketplace.json",
            ],
            Self::Antigravity => &[".antigravity-plugin/plugin.json"],
            Self::Copilot => &[".copilot-plugin/plugin.json"],
            Self::Devin => &[".devin-plugin/plugin.json"],
            Self::Hermes => &[".hermes-plugin/plugin.yaml", ".hermes-plugin/__init__.py"],
            Self::Kimi => &[".kimi-plugin/plugin.json"],
            Self::Kiro => &["plugin.json", "dev.kiro/INSTRUCTIONS.md"],
            Self::Muse => &[".muse-plugin/plugin.json", ".muse-plugin/marketplace.json"],
            Self::Gemini => &["gemini-extension.json"],
            Self::Qwen => &["qwen-extension.json"],
            Self::Pi => &["package.json", "index.js"],
            Self::OpenCode => &["package.json", "index.js", ".opencode/v1.js"],
            Self::OpenCodeConfig => &[".opencode/opencode.json"],
            Self::SkillsOnly | Self::DirectSkills => &[],
            Self::PortableBinary => {
                if cfg!(windows) {
                    &["bin/numera-comic-colorizer.exe"]
                } else {
                    &["bin/numera-comic-colorizer"]
                }
            }
        }
    }

    pub(crate) fn includes_commands(self) -> bool {
        matches!(
            self,
            Self::AgentPlugins | Self::ClaudeCode | Self::Codex | Self::Cursor | Self::Antigravity
        )
    }

    // Dedicated hosts look for their own entry points next to the skills directory.
    pub(crate) fn destination(self, source: &str) -> &str {
        match self {
            Self::Hermes => source.strip_prefix(".hermes-plugin/").unwrap_or(source),
            Self::Copilot => source.strip_prefix(".copilot-plugin/").unwrap_or(source),
            // Muse imports a local marketplace through its Claude catalog adapter.
            Self::Muse if source == ".muse-plugin/marketplace.json" => {
                ".claude-plugin/marketplace.json"
            }
            Self::DirectSkills => source.strip_prefix("skills/").unwrap_or(source),
            _ => source,
        }
    }

    pub(crate) fn source(self, destination: &str) -> Cow<'_, str> {
        if self == Self::DirectSkills {
            return Cow::Owned(format!("skills/{destination}"));
        }
        Cow::Borrowed(
            self.entry_points()
                .iter()
                .copied()
                .find(|path| self.destination(path) == destination)
                .unwrap_or(destination),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    Install,
    Update,
    Uninstall,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedFileRecord {
    pub relpath: String,
    pub sha256: String,
    pub ownership: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnershipManifest {
    pub schema_version: u32,
    pub ownership: String,
    pub format: PluginFormat,
    pub files: Vec<OwnedFileRecord>,
    #[serde(default)]
    pub created_dirs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstallConflict {
    Unowned {
        relpath: String,
    },
    Modified {
        relpath: String,
        expected_sha256: String,
        actual_sha256: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct InstallPlan {
    pub(crate) source_root: Option<PathBuf>,
    pub(crate) bundled: bool,
    pub(crate) target_root: PathBuf,
    pub(crate) mode: InstallMode,
    pub(crate) format: PluginFormat,
    pub(crate) assets: Vec<OwnedFileRecord>,
    pub(crate) allow_overwrite_modified: bool,
    pub(crate) previous_manifest_sha256: Option<String>,
    pub(crate) missing_owned: std::collections::BTreeSet<String>,
}

impl InstallPlan {
    pub fn target_root(&self) -> &Path {
        &self.target_root
    }

    pub fn mode(&self) -> InstallMode {
        self.mode
    }

    pub fn format(&self) -> PluginFormat {
        self.format
    }

    pub fn assets(&self) -> &[OwnedFileRecord] {
        &self.assets
    }
}

/// Proposed changes to owned files, relative to the selected destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstallPreview {
    pub mode: InstallMode,
    pub format: PluginFormat,
    pub write: Vec<String>,
    pub remove: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReceipt {
    pub recorded_utc: String,
    pub mode: InstallMode,
    pub format: PluginFormat,
    pub target_root: PathBuf,
    pub installed: Vec<String>,
    pub removed: Vec<String>,
    pub manifest_sha256: Option<String>,
}
