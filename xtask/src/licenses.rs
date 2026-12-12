use crate::{
    Result, emit, read_json,
    verify::{LICENSE, MANIFESTS},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};

const BANNED: &[&str] = &[
    "ureq",
    "reqwest",
    "rustls",
    "ring",
    "openssl-sys",
    "axum",
    "tokio",
    "cosmic-text",
    "harfrust",
    "swash",
    "dav1d",
    "rav1e",
    "avif-native",
    "bzip2-sys",
    "zstd-sys",
    "lzma-sys",
];

#[derive(Deserialize)]
struct Lock {
    package: Vec<Dependency>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Dependency {
    name: String,
    version: String,
    source: Option<String>,
}

pub(crate) fn lock(root: &Path) -> Result<Vec<Dependency>> {
    let mut lock: Lock = toml::from_str(&fs::read_to_string(root.join("Cargo.lock"))?)?;
    lock.package
        .sort_by(|a, b| (&a.name, &a.version, &a.source).cmp(&(&b.name, &b.version, &b.source)));
    if lock.package.is_empty() {
        return Err("empty Cargo.lock".into());
    }
    Ok(lock.package)
}

const TARGETS: [&str; 4] = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];
const GRAPH_NOTE: &str = "The release-target normal dependency graphs exclude wasm-only Tokio. The lockfile also lists unicode-bidi, used by lopdf through stringprep to normalize PDF passwords.";

pub(crate) fn ensure_allowed(root: &Path) -> Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for target in TARGETS {
        let output = std::process::Command::new(&cargo)
            .current_dir(root)
            .args([
                "tree", "--locked", "--target", target, "--edges", "normal", "--prefix", "none",
                "--format", "{p}",
            ])
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "dependency graph failed for {target}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        let graph = String::from_utf8(output.stdout)?;
        let denied: std::collections::BTreeSet<_> = graph
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .filter(|name| BANNED.contains(name))
            .collect();
        if !denied.is_empty() {
            return Err(format!(
                "banned dependencies on {target}: {}",
                denied.into_iter().collect::<Vec<_>>().join(", ")
            )
            .into());
        }
    }
    Ok(())
}

pub(crate) fn dependencies(root: &Path, out: Option<&Path>, json_output: bool) -> Result<()> {
    let rows = lock(root)?;
    ensure_allowed(root)?;
    if json_output || out.is_some_and(|p| p.extension().is_some_and(|e| e == "json")) {
        return emit(
            &json!({"banned_release_dependencies":[],"targets":TARGETS,"note":GRAPH_NOTE,"packages":rows}),
            out,
        );
    }
    let mut text = format!(
        "# Dependency audit\n\n{} locked packages. No banned package occurs in the normal dependency graph for the four release targets. {GRAPH_NOTE} This does not verify every crate's implementation language or system links.\n\n| Package | Version | Source |\n| --- | --- | --- |\n",
        rows.len()
    );
    use std::fmt::Write;
    for row in rows {
        writeln!(
            text,
            "| {} | {} | {} |",
            row.name,
            row.version,
            row.source.as_deref().unwrap_or("workspace")
        )?;
    }
    if let Some(p) = out {
        fs::write(p, text)?;
    } else {
        print!("{text}");
    }
    Ok(())
}

pub(crate) fn run(root: &Path, out: Option<&Path>, json_output: bool) -> Result<()> {
    let license = fs::read_to_string(root.join("LICENSE"))?;
    if !license.contains("GNU GENERAL PUBLIC LICENSE") || !license.contains("Version 3") {
        return Err("LICENSE is not the GPL version 3 text".into());
    }
    let root_toml: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
    if root_toml["workspace"]["package"]["license"].as_str() != Some(LICENSE) {
        return Err("workspace license mismatch".into());
    }
    let mut crates = Vec::new();
    for path in crate::verify::files(&root.join("rust"))?
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|s| s == "Cargo.toml"))
        .chain([root.join("xtask/Cargo.toml")])
    {
        let doc: toml::Value = toml::from_str(&fs::read_to_string(path)?)?;
        let package = doc.get("package").ok_or("missing crate package metadata")?;
        let setting = package.get("license").ok_or("missing crate license")?;
        if setting.as_str() != Some(LICENSE)
            && setting.get("workspace").and_then(toml::Value::as_bool) != Some(true)
        {
            return Err("crate license mismatch".into());
        }
        crates.push(
            package
                .get("name")
                .and_then(toml::Value::as_str)
                .ok_or("missing crate name")?
                .to_owned(),
        );
    }
    crates.sort();
    for path in MANIFESTS {
        let doc: Value = read_json(&root.join(path))?;
        if doc["license"] != LICENSE {
            return Err(format!("plugin license mismatch: {path}").into());
        }
    }
    let deny: toml::Value = toml::from_str(&fs::read_to_string(root.join("deny.toml"))?)?;
    let allowed = deny["licenses"]["allow"]
        .as_array()
        .ok_or("missing license allowlist")?;
    if allowed.is_empty() || allowed.iter().any(|v| v.as_str().is_none()) {
        return Err("invalid license allowlist".into());
    }
    let rows = lock(root)?;
    ensure_allowed(root)?;
    let note = "Cargo.lock does not encode third-party license expressions. Run cargo deny check licenses for per-dependency compliance.";
    if json_output || out.is_some_and(|p| p.extension().is_some_and(|e| e == "json")) {
        return emit(
            &json!({"workspace_license":LICENSE,"crates":crates,"allowed_third_party_licenses":allowed,"locked_packages":rows.len(),"note":note}),
            out,
        );
    }
    let names: Vec<_> = allowed.iter().filter_map(toml::Value::as_str).collect();
    let text = format!(
        "# License audit\n\nThe workspace and all plugin manifests use {LICENSE}.\n\nCrates: {}.\n\nThird-party license policy: {}.\n\n{note}\n",
        crates.join(", "),
        names.join(", ")
    );
    if let Some(p) = out {
        fs::write(p, text)?;
    } else {
        print!("{text}");
    }
    Ok(())
}
