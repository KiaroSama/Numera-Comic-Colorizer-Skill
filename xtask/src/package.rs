use crate::{Result, emit, local, verify};
use colorizer_ir::Sha256Digest;
use serde_json::json;
use std::{collections::BTreeSet, fs, io, io::Write, path::Path};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn platform(target: &str) -> Result<(&'static str, &'static str)> {
    let value = match target {
        "windows-x64" | "x86_64-pc-windows-msvc" => ("windows-x64", "numera-comic-colorizer.exe"),
        "windows-arm64" | "aarch64-pc-windows-msvc" => {
            ("windows-arm64", "numera-comic-colorizer.exe")
        }
        "linux-x64" | "x86_64-unknown-linux-gnu" => ("linux-x64", "numera-comic-colorizer"),
        "linux-arm64" | "aarch64-unknown-linux-gnu" => ("linux-arm64", "numera-comic-colorizer"),
        _ => return Err(format!("unsupported release target: {target}").into()),
    };
    Ok(value)
}

fn add(zip: &mut ZipWriter<&mut fs::File>, entry: &str, path: &Path, mode: u32) -> Result<()> {
    let mut file = fs::File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > 512 << 20 {
        return Err(format!("invalid release asset: {entry}").into());
    }
    zip.start_file(
        entry,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(mode),
    )?;
    io::copy(&mut file, zip)?;
    Ok(())
}

pub(crate) fn exchange_members(root: &Path) -> Result<BTreeSet<String>> {
    const PREFIX: &str = "examples/host-exchange";
    let exchange = local(root, PREFIX)?;
    let request: colorizer_ir::RenderJobRequest =
        crate::read_json(&local(&exchange, "request.json")?)?;
    request.validate()?;
    let mut expected: BTreeSet<_> = [
        "request.json",
        "attempt.json",
        "result.json",
        "outcome_unknown.json",
        "inputs.json",
        "palette.json",
        "style.json",
        "work/project.json",
        "work/source/page.png",
        "work/originals/page.png",
        "work/candidates/host-original.png",
        "work/host-capabilities.json",
        "work/masks/editable.png",
    ]
    .map(str::to_owned)
    .into_iter()
    .collect();
    for suffix in [".json", ".prompt.json", ".attempts.json"] {
        expected.insert(format!("work/jobs/{}{suffix}", request.render_job_id));
    }
    let mut actual = BTreeSet::new();
    for file in verify::files(&exchange)? {
        let name = file
            .strip_prefix(&exchange)?
            .to_str()
            .ok_or("non-UTF-8 host exchange path")?
            .replace('\\', "/");
        if name != "work/project.lock" {
            actual.insert(name);
        }
    }
    if actual != expected {
        return Err("host exchange files differ from the approved replay inventory".into());
    }
    Ok(expected
        .into_iter()
        .map(|name| format!("{PREFIX}/{name}"))
        .collect())
}

pub(crate) fn run(
    root: &Path,
    target: &str,
    binary: Option<&Path>,
    out: &Path,
    version: &str,
    source_sha: Option<&str>,
    json_output: bool,
) -> Result<()> {
    let root = &root.canonicalize()?;
    let (target, executable) = match (target, binary) {
        ("plugin-portable" | "plugin-antigravity", None) => (target, None),
        ("plugin-portable" | "plugin-antigravity", Some(_)) => {
            return Err("plugin archives cannot include a binary".into());
        }
        (_, Some(binary)) => {
            let (name, executable) = platform(target)?;
            (name, Some((executable, binary)))
        }
        (_, None) => return Err("platform archives require --binary".into()),
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let expected = env!("CARGO_PKG_VERSION");
    if version != expected {
        return Err(format!(
            "release version {version:?} does not match package version {expected}"
        )
        .into());
    }
    if source_sha.is_some_and(|sha| {
        sha.len() != 40
            || !sha
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }) {
        return Err("source SHA must be 40 lowercase hex characters".into());
    }
    verify::plugins(root)?;
    let mut members = verify::inventory(root)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    if target == "plugin-antigravity" {
        members.retain(|name| name.starts_with("skills/"));
    } else {
        members.insert(verify::INVENTORY.into());
    }
    members.insert("LICENSE".into());
    if executable.is_some() {
        members.extend(verify::schemas(root)?);
        members.extend(
            [
                "README.md",
                "assets/Logo.png",
                "config/qa-policy.json",
                "docs/architecture.md",
                "docs/character-correspondence-acceptance.md",
                "docs/colorization-transfer-coverage.md",
                "docs/compatibility.md",
                "docs/implementation-plan.md",
                "docs/known-limitations.md",
                "docs/paired-edition-guides.md",
                "docs/performance.md",
                "docs/plugin-installation.md",
                "docs/rust-colorization-toolkit.md",
                "docs/signing/publisher.json",
                "docs/specification.md",
                "docs/upstream-provenance.md",
                "docs/verification.md",
                "examples/character-correspondence/README.md",
                "examples/character-correspondence/page.png",
                "examples/character-correspondence/request.json",
                "examples/character-correspondence/result.json",
                "examples/character-correspondence/sheet.png",
                "examples/character-correspondence/sources.json",
                "examples/character-references/materials.json",
                "rust-toolchain.toml",
            ]
            .map(str::to_owned),
        );
        members.extend(exchange_members(root)?);
    }
    fs::create_dir_all(out)?;
    let name = format!("numera-comic-colorizer-{version}-{target}.zip");
    let archive = out.join(&name);
    let checksum = out.join(format!("{name}.sha256"));
    let mut temporary = tempfile::NamedTempFile::new_in(out)?;
    {
        let mut zip = ZipWriter::new(temporary.as_file_mut());
        if let Some((executable, binary)) = executable {
            add(&mut zip, &format!("bin/{executable}"), binary, 0o755)?;
        } else {
            add(
                &mut zip,
                "README.md",
                &local(root, "install/PLUGIN.md")?,
                0o644,
            )?;
            if target == "plugin-antigravity" {
                add(
                    &mut zip,
                    "plugin.json",
                    &local(root, ".antigravity-plugin/plugin.json")?,
                    0o644,
                )?;
            }
        }
        for member in &members {
            add(&mut zip, member, &local(root, member)?, 0o644)?;
        }
        if let Some(sha) = source_sha {
            zip.start_file(
                "PROVENANCE.txt",
                SimpleFileOptions::default().unix_permissions(0o644),
            )?;
            writeln!(zip, "version={version}\nsource_sha={sha}")?;
        }
        zip.finish()?.sync_all()?;
    }
    let digest = Sha256Digest::from_file(temporary.path())?;
    let mut staged_checksum = tempfile::NamedTempFile::new_in(out)?;
    writeln!(staged_checksum, "{digest}  {name}")?;
    staged_checksum.as_file().sync_all()?;
    temporary.persist_noclobber(&archive)?;
    if let Err(error) = staged_checksum.persist_noclobber(&checksum) {
        fs::remove_file(&archive)?;
        return Err(error.into());
    }
    if json_output {
        emit(
            &json!({"archive":archive,"checksum":checksum,"sha256":digest}),
            None,
        )?;
    } else {
        println!("Wrote {} and {}", archive.display(), checksum.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn reg_archive_members_rejects_unapproved_or_missing_exchange() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let fixture = root.join("examples/host-exchange");
        colorizer_host::generate_exchange_examples(&fixture).unwrap();
        let expected = exchange_members(&root).unwrap();
        assert!(!expected.iter().any(|entry| entry.ends_with(".lock")));
        let stray = fixture.join("work/jobs/private.lock");
        fs::write(&stray, b"stray").unwrap();
        assert!(exchange_members(&root).is_err());
        fs::remove_file(stray).unwrap();
        #[cfg(unix)]
        {
            let stray = fixture.join("work/jobs/alias.json");
            std::os::unix::fs::symlink(fixture.join("request.json"), &stray).unwrap();
            assert!(exchange_members(&root).is_err());
            fs::remove_file(stray).unwrap();
        }
        fs::remove_file(fixture.join("work/source/page.png")).unwrap();
        assert!(exchange_members(&root).is_err());
    }

    #[test]
    fn mismatched_version_and_malformed_source_sha_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let binary = root.path().join("not-needed");
        let package = |version, sha| {
            run(
                root.path(),
                "linux-x64",
                Some(&binary),
                root.path(),
                version,
                sha,
                false,
            )
            .unwrap_err()
            .to_string()
        };
        assert!(package("v0.0.0", None).contains("does not match"));
        for sha in [
            "",
            "ab12",
            "A123456789abcdef0123456789abcdef01234567",
            "0123456789abcdef0123456789abcdef0123456g",
        ] {
            assert!(package(env!("CARGO_PKG_VERSION"), Some(sha)).contains("40 lowercase hex"));
        }
    }

    #[test]
    fn archive_contains_provenance_and_replayable_character_reference_inputs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let bin = scratch.path().join("fixture");
        fs::write(&bin, b"package fixture").unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        run(
            root,
            "linux-x64",
            Some(&bin),
            scratch.path(),
            &format!("v{version}"),
            Some(sha),
            false,
        )
        .unwrap();
        let archive = fs::File::open(
            scratch
                .path()
                .join(format!("numera-comic-colorizer-{version}-linux-x64.zip")),
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(archive).unwrap();
        let mut provenance = String::new();
        zip.by_name("PROVENANCE.txt")
            .unwrap()
            .read_to_string(&mut provenance)
            .unwrap();
        assert_eq!(provenance, format!("version={version}\nsource_sha={sha}\n"));
        let names: Vec<_> = zip
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        let entries = names.iter().map(String::as_str).collect::<BTreeSet<_>>();
        assert_eq!(
            entries
                .iter()
                .filter(|name| name.starts_with("examples/host-exchange/"))
                .map(|name| (*name).to_owned())
                .collect::<BTreeSet<_>>(),
            exchange_members(&root.canonicalize().unwrap()).unwrap()
        );
        assert!(entries.contains("README.md"));
        for &file in entries.iter().filter(|name| name.ends_with(".md")) {
            let mut markdown = String::new();
            zip.by_name(file)
                .unwrap()
                .read_to_string(&mut markdown)
                .unwrap();
            colorizer_install::verify_package_links(file, &markdown, &entries)
                .unwrap_or_else(|error| panic!("{file}: {error}"));
        }
        for name in [
            "docs/character-correspondence-acceptance.md",
            "docs/verification.md",
            "examples/character-references/materials.json",
            "examples/character-correspondence/README.md",
            "examples/character-correspondence/page.png",
            "examples/character-correspondence/sheet.png",
            "examples/character-correspondence/request.json",
            "examples/character-correspondence/result.json",
            "examples/character-correspondence/sources.json",
        ] {
            let mut bytes = Vec::new();
            zip.by_name(name)
                .unwrap_or_else(|error| panic!("missing portable resource {name}: {error}"))
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes, fs::read(root.join(name)).unwrap(), "{name}");
        }
    }
    #[test]
    fn packaged_guides_resolve_relative_paths_inside_the_archive() {
        let entries =
            BTreeSet::from(["docs/verification.md", "examples/one/page.png", "README.md"]);
        let check =
            |text| colorizer_install::verify_package_links("docs/verification.md", text, &entries);
        check("[Home](../README.md#usage) and [examples](../examples/one/)").unwrap();
        check("`[Code](absent.md)` and [online](https://example.org/info)").unwrap();
        assert!(check("[missing](../tests/fixtures/rasters/README.md)").is_err());
        assert!(check("[outside](../../README.md)").is_err());
        assert!(check("![image](../examples/two/page.png)").is_err());
    }

    #[test]
    fn standalone_plugins_exclude_the_cli_and_keep_strict_loader_isolation() {
        // On Windows the canonical asset and its root must share the extended path prefix.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap();
        let root = workspace.as_path();
        assert!(local(root, "../plugin.json").is_err());
        let scratch = tempfile::tempdir().unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        for target in ["plugin-portable", "plugin-antigravity"] {
            let package = || {
                run(
                    root,
                    target,
                    None,
                    scratch.path(),
                    version,
                    Some(sha),
                    false,
                )
            };
            assert!(
                run(
                    root,
                    target,
                    Some(&root.join("LICENSE")),
                    scratch.path(),
                    version,
                    None,
                    false
                )
                .is_err()
            );
            package().unwrap();
            let name = format!("numera-comic-colorizer-{version}-{target}.zip");
            let archive = scratch.path().join(name);
            let before = Sha256Digest::from_file(&archive).unwrap();
            assert!(package().is_err());
            assert_eq!(Sha256Digest::from_file(&archive).unwrap(), before);
            let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
            let names: BTreeSet<String> =
                zip.file_names().map(|n| n.unwrap().into_owned()).collect();
            assert_eq!(names.len(), zip.len(), "duplicate archive member");
            for required in [
                "LICENSE",
                "README.md",
                "PROVENANCE.txt",
                "plugin.json",
            ]
            .into_iter()
            .chain(verify::SKILL_FILES)
            {
                assert!(names.contains(required), "{target} lacks {required}");
            }
            assert!(names.iter().all(|n| !n.starts_with("bin/")
                && !n.starts_with("examples/")
                && !n.starts_with(".ai/")));
            for file in include_str!("../../install/writing-skill-files.txt").lines() {
                assert!(names.contains(file), "{target} lacks {file}");
            }
            let strict = target == "plugin-antigravity";
            if strict {
                assert!(names.iter().all(|n| n.starts_with("skills/")
                    || matches!(
                        n.as_str(),
                        "LICENSE" | "README.md" | "PROVENANCE.txt" | "plugin.json"
                    )));
            } else {
                for file in verify::inventory(root).unwrap() {
                    assert!(names.contains(&file), "{file}");
                }
                assert!(names.contains(verify::INVENTORY));
            }
            let mut loader = Vec::new();
            zip.by_name("plugin.json")
                .unwrap()
                .read_to_end(&mut loader)
                .unwrap();
            let source = if strict {
                ".antigravity-plugin/plugin.json"
            } else {
                "plugin.json"
            };
            assert_eq!(loader, fs::read(root.join(source)).unwrap());
        }
        assert!(
            run(
                root,
                "linux-x64",
                None,
                scratch.path(),
                version,
                None,
                false
            )
            .is_err()
        );
    }

    #[test]
    fn target_names_match_the_release_matrix() {
        assert_eq!(
            platform("aarch64-pc-windows-msvc").unwrap(),
            ("windows-arm64", "numera-comic-colorizer.exe")
        );
        assert_eq!(
            platform("linux-x64").unwrap(),
            ("linux-x64", "numera-comic-colorizer")
        );
        assert!(platform("i686-pc-windows-msvc").is_err());
    }
}
