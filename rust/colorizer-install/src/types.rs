use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const OWNERSHIP_MARKER: &str = "numera-comic-colorizer";
pub const OWNERSHIP_MANIFEST: &str = ".numera-comic-colorizer-install.json";
pub(crate) const TRANSACTION_DIR: &str = ".numera-comic-colorizer-transaction";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    AgentPlugins,
    ClaudeCode,
    Codex,
    Cursor,
    Antigravity,
    PortableBinary,
}

impl PluginFormat {
    pub(crate) fn manifest(self) -> &'static str {
        match self {
            Self::AgentPlugins => "plugin.json",
            Self::ClaudeCode => ".claude-plugin/plugin.json",
            Self::Codex => ".codex-plugin/plugin.json",
            Self::Cursor => ".cursor-plugin/plugin.json",
            Self::Antigravity => ".antigravity-plugin/plugin.json",
            Self::PortableBinary => {
                if cfg!(windows) {
                    "bin/numera-comic-colorizer.exe"
                } else {
                    "bin/numera-comic-colorizer"
                }
            }
        }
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
    pub(crate) target_root: PathBuf,
    pub(crate) mode: InstallMode,
    pub(crate) format: PluginFormat,
    pub(crate) assets: Vec<OwnedFileRecord>,
    pub(crate) allow_overwrite_modified: bool,
    pub(crate) previous_manifest_sha256: Option<String>,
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
