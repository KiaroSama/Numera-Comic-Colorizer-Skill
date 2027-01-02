use crate::{
    Result, emit,
    verify::{LICENSE, MANIFESTS},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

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

// These runtime exclusions have a deliberately narrower scope than cargo-deny's
// dependency policy. Keep each rationale in deny.toml as well.
const RELEASE_ONLY: &[&str] = &["cosmic-text", "harfrust", "swash", "avif-native"];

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

fn check_ban_lists(compiled: &[&str], release_only: &[&str], deny: &[&str]) -> Result<()> {
    let checked = |names: &[&str]| {
        let set: BTreeSet<String> = names.iter().map(|name| (*name).to_owned()).collect();
        if set.len() != names.len() {
            return Err("duplicate name in dependency ban policy");
        }
        Ok(set)
    };
    let compiled = checked(compiled)?;
    let release_only = checked(release_only)?;
    let deny = checked(deny)?;
    if !release_only.is_subset(&compiled)
        || !release_only.is_disjoint(&deny)
        || compiled
            .difference(&release_only)
            .cloned()
            .collect::<BTreeSet<_>>()
            != deny
    {
        return Err("compiled dependency and cargo-deny bans differ outside RELEASE_ONLY".into());
    }
    Ok(())
}

fn ensure_policy(root: &Path) -> Result<()> {
    let deny: toml::Value = toml::from_str(&fs::read_to_string(root.join("deny.toml"))?)?;
    let names = deny["bans"]["deny"]
        .as_array()
        .ok_or("missing cargo-deny bans")?
        .iter()
        .map(|entry| {
            entry
                .get("name")
                .and_then(toml::Value::as_str)
                .ok_or("invalid cargo-deny ban")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let targets = deny["graph"]["targets"]
        .as_array()
        .ok_or("missing cargo-deny targets")?
        .iter()
        .map(|target| target.as_str().ok_or("invalid cargo-deny target"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if targets != TARGETS {
        return Err("cargo-deny release targets differ from xtask".into());
    }
    check_ban_lists(BANNED, RELEASE_ONLY, &names)
}

fn cargo_tree(root: &Path, target: &str) -> Result<String> {
    let output = std::process::Command::new("cargo")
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
    Ok(String::from_utf8(output.stdout)?)
}

fn check_graphs(mut tree: impl FnMut(&str) -> Result<String>) -> Result<()> {
    for target in TARGETS {
        let graph = tree(target)?;
        let denied: BTreeSet<_> = graph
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

/// One successful, process-local graph and lockfile check shared by hygiene reports.
pub(crate) struct CheckedDependencies {
    rows: Vec<Dependency>,
}

impl CheckedDependencies {
    fn check_with(root: &Path, tree: impl FnMut(&str) -> Result<String>) -> Result<Self> {
        ensure_policy(root)?;
        let rows = lock(root)?;
        check_graphs(tree)?;
        Ok(Self { rows })
    }

    pub(crate) fn check(root: &Path) -> Result<Self> {
        Self::check_with(root, |target| cargo_tree(root, target))
    }
}

pub(crate) fn dependencies(root: &Path, out: Option<&Path>, json_output: bool) -> Result<()> {
    dependency_report(&CheckedDependencies::check(root)?, out, json_output)
}

fn dependency_json(checked: &CheckedDependencies) -> Value {
    json!({"banned_release_dependencies":[],"targets":TARGETS,"note":GRAPH_NOTE,"packages":checked.rows})
}

fn dependency_report(
    checked: &CheckedDependencies,
    out: Option<&Path>,
    json_output: bool,
) -> Result<()> {
    let rows = &checked.rows;
    if json_output || out.is_some_and(|p| p.extension().is_some_and(|e| e == "json")) {
        return emit(&dependency_json(checked), out);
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
    license_report(root, &CheckedDependencies::check(root)?, out, json_output)
}

const LICENSE_NOTE: &str = "Cargo.lock does not encode third-party license expressions. Run cargo deny check licenses for per-dependency compliance.";

struct LicenseDetails {
    crates: Vec<String>,
    allowed: Vec<String>,
}

impl LicenseDetails {
    fn json(&self, checked: &CheckedDependencies) -> Value {
        json!({"workspace_license":LICENSE,"crates":self.crates,"allowed_third_party_licenses":self.allowed,"locked_packages":checked.rows.len(),"note":LICENSE_NOTE})
    }
}

fn license_details(root: &Path) -> Result<LicenseDetails> {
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
        let doc: Value = crate::verify::read_manifest(&root.join(path))?;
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
    Ok(LicenseDetails {
        crates,
        allowed: allowed
            .iter()
            .filter_map(toml::Value::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

fn license_report(
    root: &Path,
    checked: &CheckedDependencies,
    out: Option<&Path>,
    json_output: bool,
) -> Result<()> {
    let details = license_details(root)?;
    if json_output || out.is_some_and(|p| p.extension().is_some_and(|e| e == "json")) {
        return emit(&details.json(checked), out);
    }
    let text = format!(
        "# License audit\n\nThe workspace and all plugin manifests use {LICENSE}.\n\nCrates: {}.\n\nThird-party license policy: {}.\n\n{LICENSE_NOTE}\n",
        details.crates.join(", "),
        details.allowed.join(", ")
    );
    if let Some(p) = out {
        fs::write(p, text)?;
    } else {
        print!("{text}");
    }
    Ok(())
}

pub(crate) fn hygiene(root: &Path, json_output: bool) -> Result<()> {
    let checked = CheckedDependencies::check(root)?;
    // Verify the same public assets and produce the same reports using the
    // checked graph. The token exists only for this invocation.
    if json_output {
        let verification = crate::verify::checked_json(root, &checked)?;
        return emit(
            &combined_json(verification, &checked, &license_details(root)?),
            None,
        );
    }
    crate::verify::run_checked(root, false, &checked)?;
    dependency_report(&checked, None, false)?;
    license_report(root, &checked, None, false)
}

fn combined_json(
    verification: Value,
    checked: &CheckedDependencies,
    licenses: &LicenseDetails,
) -> Value {
    json!({"verification": verification, "dependencies": dependency_json(checked), "licenses": licenses.json(checked)})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_json;

    #[test]
    fn reg_ban_lists_rejects_omissions_extras_and_duplicates() {
        let compiled = ["a", "b", "c"];
        let release = ["c"];
        assert!(check_ban_lists(&compiled, &release, &["a", "b"]).is_ok());
        for deny in [
            vec!["a"],
            vec!["a", "b", "d"],
            vec!["a", "b", "b"],
            vec!["a", "b", "c"],
        ] {
            assert!(check_ban_lists(&compiled, &release, &deny).is_err());
        }
        assert!(check_ban_lists(&["a", "a"], &[], &["a"]).is_err());
        assert!(check_ban_lists(&compiled, &["c", "c"], &["a", "b"]).is_err());
    }

    #[test]
    fn reg_ban_lists_matches_repository_policy() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        ensure_policy(&root).unwrap();
    }

    #[test]
    fn reg_tree_reuse_combines_three_json_reports_as_one_document() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut count = 0;
        let checked = CheckedDependencies::check_with(&root, |_| {
            count += 1;
            Ok("allowed v1.0.0".into())
        })
        .unwrap();
        let verification =
            json!({"verified": true, "schemas": 13, "plugin_manifests": 16, "rust_files": 1});
        let licenses = license_details(&root).unwrap();
        let expected = combined_json(verification.clone(), &checked, &licenses);
        let tmp = tempfile::tempdir().unwrap();
        let report = tmp.path().join("hygiene.json");
        emit(&expected, Some(&report)).unwrap();
        let parsed: Value = read_json(&report).unwrap();
        assert_eq!(parsed["verification"], verification);
        assert_eq!(parsed["dependencies"], dependency_json(&checked));
        assert_eq!(parsed["licenses"], licenses.json(&checked));
        assert_eq!(count, TARGETS.len());
    }

    #[test]
    fn reg_tree_reuse_checks_four_targets_once_and_preserves_reports() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut calls = Vec::new();
        let checked = CheckedDependencies::check_with(&root, |target| {
            calls.push(target.to_owned());
            Ok("allowed v1.0.0".into())
        })
        .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let deps = tmp.path().join("deps.json");
        let licenses = tmp.path().join("licenses.json");
        dependency_report(&checked, Some(&deps), true).unwrap();
        license_report(&root, &checked, Some(&licenses), true).unwrap();
        assert_eq!(calls, TARGETS);
        let report: Value = read_json(&deps).unwrap();
        assert_eq!(report["targets"], json!(TARGETS));
        assert_eq!(report["banned_release_dependencies"], json!([]));
        let license: Value = read_json(&licenses).unwrap();
        assert_eq!(
            license["locked_packages"],
            report["packages"].as_array().unwrap().len()
        );
        for _ in 0..3 {
            let mut count = 0;
            CheckedDependencies::check_with(&root, |_| {
                count += 1;
                Ok("allowed v1.0.0".into())
            })
            .unwrap();
            assert_eq!(count, 4);
        }
        assert!(
            CheckedDependencies::check_with(&root, |target| Ok(if target == TARGETS[2] {
                "tokio v1.0.0".into()
            } else {
                "allowed v1.0.0".into()
            }))
            .is_err()
        );
    }
}
