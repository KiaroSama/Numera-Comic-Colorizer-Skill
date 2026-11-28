use crate::{Result, emit, local, verify};
use colorizer_ir::Sha256Digest;
use serde_json::json;
use std::{collections::BTreeSet, fs, io, path::Path};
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

pub(crate) fn run(
    root: &Path,
    target: &str,
    binary: &Path,
    out: &Path,
    version: &str,
    json_output: bool,
) -> Result<()> {
    let (target, executable) = platform(target)?;
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.is_empty()
        || version.len() > 64
        || !version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
        || !version.as_bytes()[0].is_ascii_digit()
    {
        return Err("invalid release version".into());
    }
    let mut members: BTreeSet<String> = verify::inventory(root)?.into_iter().collect();
    members.extend(verify::schemas(root)?);
    members.extend(
        [
            "LICENSE",
            "README.md",
            "docs/signing/publisher.json",
            "config/qa-policy.json",
            verify::INVENTORY,
        ]
        .map(str::to_owned),
    );
    let exchange = local(root, "examples/host-exchange")?;
    for file in verify::files(&exchange)? {
        let name = file
            .strip_prefix(root)?
            .to_str()
            .ok_or("non-UTF-8 package path")?
            .replace('\\', "/");
        if !name.ends_with(".lock") {
            members.insert(name);
        }
    }
    fs::create_dir_all(out)?;
    let name = format!("numera-comic-colorizer-{version}-{target}.zip");
    let archive = out.join(&name);
    let checksum = out.join(format!("{name}.sha256"));
    let mut temporary = tempfile::NamedTempFile::new_in(out)?;
    {
        let mut zip = ZipWriter::new(temporary.as_file_mut());
        add(&mut zip, &format!("bin/{executable}"), binary, 0o755)?;
        for member in &members {
            add(&mut zip, member, &local(root, member)?, 0o644)?;
        }
        zip.finish()?.sync_all()?;
    }
    let digest = Sha256Digest::from_file(temporary.path())?;
    let mut staged_checksum = tempfile::NamedTempFile::new_in(out)?;
    use std::io::Write;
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
    use super::platform;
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
