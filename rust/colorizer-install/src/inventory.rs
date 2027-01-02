use std::collections::BTreeSet;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Parser, Tag};
use sha2::{Digest, Sha256};

use crate::types::TRANSACTION_DIR;
use crate::{
    InstallError, InstallResult, OWNERSHIP_MANIFEST, OWNERSHIP_MARKER, OwnedFileRecord,
    PluginFormat,
};

const INVENTORY: &str = "install/skill-files.txt";
const EDITORIAL_INVENTORY: &str = "install/writing-skill-files.txt";
const EDITORIAL_ASSETS: &str = include_str!("../../../install/writing-skill-files.txt");
const EDITORIAL_MARKER: &str = "Includes four native editorial writing guides";
const LEGACY_161_DESCRIPTION: &str = "Use when coloring manga, manhwa, manhua, or comics. Preserve ink, text, and screentones. Start from page art or resume work. Check requests, review color proposals, and verify PNG, CBZ, or PDF exports. Use approved colors and character sheets if provided.";
const LEGACY_161_INVENTORY: &str = include_str!("legacy-v1.6.1-inventory.txt");
pub(crate) const SKILL_FILES: [&str; 6] = [
    "skills/numera-comic-colorizer/SKILL.md",
    "skills/numera-comic-colorizer-character-sheets/SKILL.md",
    "skills/persian/SKILL.md",
    "skills/persian-writing/SKILL.md",
    "skills/avoid-ai-writing/SKILL.md",
    "skills/ux-writing/SKILL.md",
];
const REQUIRED_COMMANDS: [&str; 5] = [
    "commands/colorize.md",
    "commands/qa.md",
    "commands/references.md",
    "commands/repair.md",
    "commands/resume.md",
];
const COPILOT_COMMANDS: [&str; 5] = [
    "com.github.copilot/commands/colorize.md",
    "com.github.copilot/commands/qa.md",
    "com.github.copilot/commands/references.md",
    "com.github.copilot/commands/repair.md",
    "com.github.copilot/commands/resume.md",
];
pub(crate) const MAX_METADATA_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn required_commands(format: PluginFormat) -> &'static [&'static str] {
    match format {
        PluginFormat::Copilot => &COPILOT_COMMANDS,
        format if format.includes_commands() => &REQUIRED_COMMANDS,
        _ => &[],
    }
}

pub(crate) fn safe_rel(path: &str) -> InstallResult<()> {
    let invalid = path.split('/').any(|part| {
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        part.is_empty()
            || part.ends_with(['.', ' '])
            || reserved
            || part
                .chars()
                .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
    });
    if invalid {
        return Err(InstallError::UnsafePath(path.into()));
    }
    Ok(())
}

pub(crate) fn asset_path(path: &str) -> InstallResult<()> {
    safe_rel(path)?;
    let top = path.split('/').next().unwrap_or_default();
    if [OWNERSHIP_MANIFEST, TRANSACTION_DIR]
        .iter()
        .any(|name| top.eq_ignore_ascii_case(name))
    {
        return Err(InstallError::UnsafePath(path.into()));
    }
    Ok(())
}

pub(crate) fn unique_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> InstallResult<()> {
    let mut keys = BTreeSet::new();
    for path in paths {
        asset_path(path)?;
        if !keys.insert(path.to_uppercase()) {
            return Err(InstallError::Invalid(
                "duplicate or case-aliasing asset paths",
            ));
        }
    }
    for key in &keys {
        if key
            .match_indices('/')
            .any(|(index, _)| keys.contains(&key[..index]))
        {
            return Err(InstallError::Invalid(
                "an asset path is an ancestor of another asset",
            ));
        }
    }
    Ok(())
}

pub(crate) fn metadata(path: &Path) -> InstallResult<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            let reparse = {
                use std::os::windows::fs::MetadataExt;
                meta.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let reparse = false;
            if meta.file_type().is_symlink() || reparse {
                return Err(InstallError::UnsafePath(path.into()));
            }
            Ok(Some(meta))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn checked(root: &Path, rel: &str, directory: bool) -> InstallResult<Option<PathBuf>> {
    safe_rel(rel)?;
    let mut path = root.to_owned();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let Some(meta) = metadata(&path)? else {
            return Ok(None);
        };
        if (parts.peek().is_some() || directory) && !meta.is_dir()
            || parts.peek().is_none() && !directory && !meta.is_file()
        {
            return Err(InstallError::UnsafePath(path));
        }
    }
    if fs::canonicalize(&path)? != path {
        return Err(InstallError::UnsafePath(path));
    }
    Ok(Some(path))
}

pub(crate) fn normalize_root(path: &Path) -> InstallResult<PathBuf> {
    let absolute = std::path::absolute(path)?;
    if absolute
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(InstallError::UnsafePath(absolute));
    }
    let mut normalized = None;
    for ancestor in absolute
        .ancestors()
        .filter(|part| part.has_root())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if let Some(meta) = metadata(ancestor)? {
            if !meta.is_dir() {
                return Err(InstallError::UnsafePath(ancestor.into()));
            }
            normalized = Some(fs::canonicalize(ancestor)?);
        } else {
            let base = normalized
                .as_mut()
                .ok_or(InstallError::UnsafePath(absolute.clone()))?;
            let name = ancestor
                .file_name()
                .ok_or(InstallError::UnsafePath(absolute.clone()))?;
            let name = name
                .to_str()
                .ok_or(InstallError::UnsafePath(ancestor.into()))?;
            safe_rel(name)?;
            base.push(name);
        }
    }
    normalized.ok_or(InstallError::UnsafePath(absolute))
}

pub(crate) fn read_metadata(path: &Path) -> InstallResult<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)?;
    check_metadata_size(bytes.len() as u64)?;
    Ok(bytes)
}

// Every manifest and journal we publish must fit the recovery reader.
pub(crate) fn check_metadata_size(size: u64) -> InstallResult<()> {
    if size > MAX_METADATA_BYTES {
        return Err(InstallError::Invalid(
            "installer metadata exceeds its size limit",
        ));
    }
    Ok(())
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(2 * bytes.len());
    for &byte in bytes {
        result.push(char::from(HEX[usize::from(byte >> 4)]));
        result.push(char::from(HEX[usize::from(byte & 15)]));
    }
    result
}

pub(crate) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn digest_file(path: &Path) -> InstallResult<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => hash.update(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(hex(hash.finalize().as_slice()))
}

pub(crate) fn current_digest(root: &Path, rel: &str) -> InstallResult<Option<String>> {
    checked(root, rel, false)?
        .as_deref()
        .map(digest_file)
        .transpose()
}

#[cfg(unix)]
pub(crate) fn require_owner_execute(
    metadata: &Metadata,
    message: &'static str,
) -> InstallResult<()> {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o100 == 0 {
        return Err(InstallError::Invalid(message));
    }
    Ok(())
}

fn skill_asset(path: &str) -> bool {
    SKILL_FILES
        .iter()
        .any(|skill| path.starts_with(skill.trim_end_matches("SKILL.md")))
}

// Parse actual links so titles and reference definitions resolve correctly,
// and Markdown examples inside code blocks do not become required files.
fn skill_digest(file: &str, bytes: &[u8], files: &BTreeSet<&str>) -> InstallResult<String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| InstallError::Invalid("bundled skill documents must be UTF-8"))?;
    if SKILL_FILES.contains(&file) {
        let name = file
            .strip_prefix("skills/")
            .unwrap()
            .trim_end_matches("/SKILL.md");
        let normalized = text.replace("\r\n", "\n");
        let (header, body) = normalized
            .split_once("\n---\n")
            .ok_or(InstallError::Invalid("invalid bundled skill header"))?;
        let expected = format!("name: {name}");
        let mut lines = header.lines();
        if lines.next() != Some("---")
            || lines.next() != Some(expected.as_str())
            || lines
                .find_map(|line| line.strip_prefix("description: "))
                .is_none_or(|description| description.trim().is_empty())
            || body.trim().is_empty()
        {
            return Err(InstallError::Invalid(
                "invalid bundled skill header or empty content",
            ));
        }
    }
    document_links(file, text, files, true)?;
    // Hash the exact bytes we parsed, even if the bundle changes during planning.
    Ok(digest(bytes))
}

/// Validate a portable guide against the paths in its ZIP, including images and directories.
#[cfg(feature = "verification")]
pub fn verify_package_links(file: &str, text: &str, files: &BTreeSet<&str>) -> InstallResult<()> {
    safe_rel(file)?;
    document_links(file, text, files, false)
}

fn external_link(dest: &str, skills_only: bool) -> bool {
    dest.starts_with("//")
        || dest.split_once(':').is_some_and(|(scheme, _)| {
            // Portable archives must reject drive letters and colons inside local paths.
            skills_only
                || (scheme.len() > 1
                    && scheme.as_bytes()[0].is_ascii_alphabetic()
                    && scheme
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)))
        })
}

fn archive_directory(target: &str, files: &BTreeSet<&str>) -> bool {
    // ZIPs can omit directory entries. A valid file below this directory proves it exists.
    files.iter().any(|path| {
        (target.is_empty()
            || path
                .strip_prefix(target)
                .is_some_and(|tail| tail.starts_with('/')))
            && safe_rel(path).is_ok()
    })
}

fn document_links(
    file: &str,
    text: &str,
    files: &BTreeSet<&str>,
    skills_only: bool,
) -> InstallResult<()> {
    for event in Parser::new(text) {
        let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event else {
            continue;
        };
        let dest = dest_url.split(['#', '?']).next().unwrap_or_default();
        if dest.is_empty() || external_link(dest, skills_only) {
            continue;
        }
        let link = percent_decode_str(dest)
            .decode_utf8()
            .map_err(|_| InstallError::Invalid("skill link must be valid UTF-8"))?;
        if skills_only && !link.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        let mut parts: Vec<_> = file.split('/').collect();
        parts.pop();
        let directory_only = matches!(link.rsplit('/').next(), Some("" | "." | ".."));
        for part in link.split_terminator('/') {
            match part {
                "." => (),
                ".." => {
                    parts
                        .pop()
                        .ok_or(InstallError::Invalid("invalid skill link"))?;
                }
                name => {
                    if !skills_only {
                        safe_rel(name)?;
                    }
                    parts.push(name);
                }
            }
        }
        let target = parts.join("/");
        if skills_only && (!skill_asset(&target) || safe_rel(&target).is_err()) {
            return Err(InstallError::Invalid("invalid relative skill link"));
        }
        if (!directory_only && files.contains(target.as_str()))
            || (!skills_only && archive_directory(&target, files))
        {
            continue;
        }
        return Err(InstallError::MissingGuide {
            document: file.to_owned(),
            destination: if target.is_empty() {
                ".".to_owned()
            } else {
                target
            },
        });
    }
    Ok(())
}

// The first five layouts predate the second skill. Classify them from the
// exact loader bytes whose digest staging will check, never a second read.
fn validate_bundle(
    root: &Path,
    format: PluginFormat,
    paths: &[String],
) -> InstallResult<Option<(&'static str, String)>> {
    let has = |name: &str| paths.iter().any(|p| p == name);
    let entries = format.entry_points();
    let mut loader = None;
    let mut requires_editorial = false;
    let mut published_legacy_161 = false;
    let mut single_skill = false;
    let mut predates_cursor_index = false;
    let mut legacy_layout = false;
    let commands = required_commands(format);
    if !commands.is_empty() {
        let primary = entries[0];
        let path = checked(root, primary, false)?
            .ok_or_else(|| InstallError::MissingAsset(primary.to_owned()))?;
        let bytes = read_metadata(&path)?;
        let doc: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes)?;
        published_legacy_161 = doc.get("name").and_then(|value| value.as_str())
            == Some(OWNERSHIP_MARKER)
            && doc.get("version").and_then(|value| value.as_str()) == Some("1.6.1")
            && doc.get("description").and_then(|value| value.as_str())
                == Some(LEGACY_161_DESCRIPTION);
        requires_editorial = doc
            .get("description")
            .and_then(|value| value.as_str())
            .is_some_and(|value| value.contains(EDITORIAL_MARKER));
        loader = Some((primary, digest(&bytes)));
        if format.includes_commands()
            && doc.get("name").and_then(|v| v.as_str()) == Some(OWNERSHIP_MARKER)
        {
            let version = doc.get("version").and_then(|v| v.as_str());
            single_skill = matches!(
                version,
                Some("1.0.0" | "1.0.1" | "1.0.2" | "1.0.3" | "1.0.4")
            ) && !has(SKILL_FILES[1])
                && checked(root, SKILL_FILES[1], false)?.is_none();
            predates_cursor_index = single_skill
                || matches!(
                    version,
                    Some("1.0.5" | "1.0.6" | "1.1.0" | "1.2.0" | "1.2.1" | "1.2.2")
                );
        }
        legacy_layout = format.includes_commands()
            && (!doc.contains_key("version")
                || (single_skill
                    && paths
                        .iter()
                        .any(|p| p.starts_with("skills/") && p.ends_with("/SKILL.md"))))
            && !paths.iter().any(|p| skill_asset(p))
            && checked(root, SKILL_FILES[0], false)?.is_none()
            && checked(root, SKILL_FILES[1], false)?.is_none();
        let current = doc.get("name").and_then(|v| v.as_str()) == Some(OWNERSHIP_MARKER)
            && doc.get("version").and_then(|v| v.as_str()) == Some(env!("CARGO_PKG_VERSION"));
        let has_copilot_commands =
            format == PluginFormat::Copilot && commands.iter().any(|command| has(command));
        for &command in commands {
            if !has(command)
                && (current || has_copilot_commands || checked(root, command, false)?.is_some())
            {
                return Err(InstallError::MissingAsset(command.to_owned()));
            }
        }
    }
    for (index, &entry) in entries.iter().enumerate() {
        if has(entry) {
            continue;
        }
        // The early Claude archives shipped without the catalog, as did
        // Cursor through 1.2.2. A known historical loader must still exist.
        if index > 0
            && ((single_skill && format == PluginFormat::ClaudeCode)
                || (predates_cursor_index && format == PluginFormat::Cursor)
                || (legacy_layout && checked(root, entry, false)?.is_none()))
        {
            continue;
        }
        return Err(InstallError::MissingAsset(entry.to_owned()));
    }
    if !legacy_layout {
        for name in SKILL_FILES
            .into_iter()
            .take(if single_skill { 1 } else { 2 })
        {
            if !has(name) {
                return Err(InstallError::MissingAsset(name.to_owned()));
            }
        }
    }
    // Genuine historical bundles may contain the native pair only. New
    // descriptors, the explicit signed inventory, or any editorial asset
    // identify a bundle that must have the full reviewed guide/data closure.
    // Updates cannot remove an already-owned required skill (apply::inspect).
    let editorial = &SKILL_FILES[2..];
    let is_editorial_asset = |path: &str| {
        editorial
            .iter()
            .any(|skill| path.starts_with(skill.trim_end_matches("SKILL.md")))
    };
    for name in std::iter::once("plugin.json").chain(entries.first().copied()) {
        if let Some(path) = checked(root, name, false)? {
            let bytes = read_metadata(&path)?;
            requires_editorial |=
                std::str::from_utf8(&bytes).is_ok_and(|text| text.contains(EDITORIAL_MARKER));
            if let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                published_legacy_161 |= doc["name"].as_str() == Some(OWNERSHIP_MARKER)
                    && doc["version"].as_str() == Some("1.6.1")
                    && doc["description"].as_str() == Some(LEGACY_161_DESCRIPTION);
            }
        }
    }
    let marker = checked(root, EDITORIAL_INVENTORY, false)?;
    requires_editorial |= marker.is_some()
        || has(EDITORIAL_INVENTORY)
        || paths.iter().any(|path| is_editorial_asset(path));
    for name in editorial {
        requires_editorial |= checked(root, name, false)?.is_some();
    }
    if requires_editorial {
        if !has(EDITORIAL_INVENTORY) {
            return Err(InstallError::MissingAsset(EDITORIAL_INVENTORY.to_owned()));
        }
        let marker =
            marker.ok_or_else(|| InstallError::MissingAsset(EDITORIAL_INVENTORY.to_owned()))?;
        let bytes = read_metadata(&marker)?;
        let declared = std::str::from_utf8(&bytes)
            .map_err(|_| InstallError::Invalid("editorial inventory must be UTF-8"))?;
        let expected: BTreeSet<_> = EDITORIAL_ASSETS.lines().collect();
        if declared.lines().collect::<Vec<_>>() != EDITORIAL_ASSETS.lines().collect::<Vec<_>>()
            || paths
                .iter()
                .map(String::as_str)
                .filter(|path| is_editorial_asset(path))
                .collect::<BTreeSet<_>>()
                != expected
        {
            return Err(InstallError::Invalid(
                "incomplete or unexpected editorial skill inventory",
            ));
        }
        for name in expected {
            if checked(root, name, false)?.is_none() {
                return Err(InstallError::MissingAsset(name.to_owned()));
            }
        }
    } else if published_legacy_161
        && paths.iter().map(String::as_str).collect::<BTreeSet<_>>()
            != LEGACY_161_INVENTORY.lines().collect::<BTreeSet<_>>()
    {
        // Two releases share the executable version during development.
        // Accept the published two-skill archive only with its exact inventory.
        return Err(InstallError::Invalid(
            "incomplete historical skill inventory",
        ));
    }
    Ok(loader)
}

pub(crate) fn inventory(
    root: &Path,
    format: PluginFormat,
    explicit: Option<&[String]>,
) -> InstallResult<Vec<OwnedFileRecord>> {
    let mut loader = None;
    let paths = if let Some(paths) = explicit {
        paths.to_vec()
    } else if format == PluginFormat::PortableBinary {
        vec![format.entry_points()[0].to_owned()]
    } else {
        let file = checked(root, INVENTORY, false)?
            .ok_or(InstallError::Invalid("install/skill-files.txt is missing"))?;
        let text = String::from_utf8(read_metadata(&file)?)
            .map_err(|_| InstallError::Invalid("install/skill-files.txt must be UTF-8"))?;
        let mut paths: Vec<_> = text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect();
        unique_paths(paths.iter().map(String::as_str))?;
        let entries = format.entry_points();
        loader = validate_bundle(root, format, &paths)?;
        paths.retain(|path| {
            entries.contains(&path.as_str())
                || (format == PluginFormat::Copilot
                    && required_commands(format).contains(&path.as_str()))
                || (format.includes_commands() && path.starts_with("commands/"))
                || (format.includes_commands() && path.starts_with("skills/"))
                || skill_asset(path)
        });
        paths
    };
    unique_paths(paths.iter().map(String::as_str))?;
    if paths.is_empty() {
        return Err(InstallError::Invalid("no files to install"));
    }
    let files: BTreeSet<_> = paths.iter().map(String::as_str).collect();
    files
        .iter()
        .map(|&relpath| {
            let path = checked(root, relpath, false)?.ok_or_else(|| {
                if explicit.is_some() || format == PluginFormat::PortableBinary {
                    InstallError::Changed(root.join(relpath))
                } else {
                    InstallError::MissingAsset(relpath.to_owned())
                }
            })?;
            #[cfg(unix)]
            if format == PluginFormat::PortableBinary && format.entry_points().contains(&relpath) {
                require_owner_execute(
                    &fs::metadata(&path)?,
                    "portable binary source requires owner execute permission",
                )?;
            }
            let sha256 = if let Some((name, hash)) = &loader
                && *name == relpath
            {
                hash.clone()
            } else if explicit.is_none()
                && skill_asset(relpath)
                && relpath.to_ascii_lowercase().ends_with(".md")
            {
                skill_digest(relpath, &read_metadata(&path)?, &files)?
            } else {
                digest_file(&path)?
            };
            let destination = if explicit.is_none() {
                format.destination(relpath)
            } else {
                relpath
            };
            Ok(OwnedFileRecord {
                relpath: destination.to_owned(),
                sha256,
                ownership: OWNERSHIP_MARKER.to_owned(),
            })
        })
        .collect()
}
