use crate::{Result, emit, local, read_json};
use colorizer_ir::{RenderAttempt, RenderJobRequest, RenderJobResult, ResultOutcome, Sha256Digest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub(crate) const MANIFESTS: [&str; 13] = [
    "plugin.json",
    ".claude-plugin/plugin.json",
    ".codex-plugin/plugin.json",
    ".cursor-plugin/plugin.json",
    ".antigravity-plugin/plugin.json",
    ".copilot-plugin/plugin.json",
    ".devin-plugin/plugin.json",
    ".hermes-plugin/plugin.yaml",
    ".kimi-plugin/plugin.json",
    ".muse-plugin/plugin.json",
    "gemini-extension.json",
    "qwen-extension.json",
    "package.json",
];
const MUSE_MARKET: &str = ".muse-plugin/marketplace.json";
pub(crate) const MARKET: &str = ".agents/plugins/marketplace.json";
const CLAUDE_MARKET: &str = ".claude-plugin/marketplace.json";
const CURSOR_MARKET: &str = ".cursor-plugin/marketplace.json";
const OPEN_CODE_CONFIG: &str = ".opencode/opencode.json";
const HOST_GUIDES: [&str; 4] = [
    ".hermes-plugin/INSTALL.md",
    ".opencode/INSTALL.md",
    ".pi/extensions/INSTALL.md",
    "dev.kiro/INSTRUCTIONS.md",
];
pub(crate) const INVENTORY: &str = "install/skill-files.txt";
pub(crate) const LICENSE: &str = "GPL-3.0-or-later";
pub(crate) const SKILL_FILES: [&str; 6] = [
    "skills/numera-comic-colorizer/SKILL.md",
    "skills/numera-comic-colorizer-character-sheets/SKILL.md",
    "skills/persian/SKILL.md",
    "skills/persian-writing/SKILL.md",
    "skills/avoid-ai-writing/SKILL.md",
    "skills/ux-writing/SKILL.md",
];
const SCHEMAS: [&str; 13] = [
    "project",
    "references",
    "color-bible",
    "character-references",
    "correspondence-sources",
    "correspondence-request",
    "correspondence-result",
    "style-lock",
    "masks",
    "host-capabilities",
    "render-job",
    "render-result",
    "review",
];

pub(crate) fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            return Err(format!("unexpected symlink: {}", entry.path().display()).into());
        }
        if ty.is_dir() {
            out.extend(files(&entry.path())?);
        } else if ty.is_file() {
            out.push(entry.path());
        }
    }
    out.sort();
    Ok(out)
}

pub(crate) fn inventory(root: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(root.join(INVENTORY))?;
    let entries: Vec<_> = text.lines().map(str::to_owned).collect();
    if entries.is_empty() || entries.windows(2).any(|w| w[0] >= w[1]) {
        return Err("skill inventory is empty, unsorted, or contains duplicate paths".into());
    }
    let mut expected: BTreeSet<String> = MANIFESTS
        .into_iter()
        .chain([
            MARKET,
            CLAUDE_MARKET,
            CURSOR_MARKET,
            MUSE_MARKET,
            OPEN_CODE_CONFIG,
            "install/PLUGIN.md",
            "install/writing-skill-files.txt",
            ".hermes-plugin/__init__.py",
            ".opencode/v1.js",
            "index.js",
        ])
        .chain(HOST_GUIDES)
        .map(str::to_owned)
        .collect();
    for base in ["com.github.copilot/commands", "commands", "skills"] {
        for file in files(&root.join(base))? {
            expected.insert(
                file.strip_prefix(root)?
                    .to_str()
                    .ok_or("non-UTF-8 asset path")?
                    .replace('\\', "/"),
            );
        }
    }
    if let Some(path) = SKILL_FILES.iter().find(|&&path| !expected.contains(path)) {
        return Err(format!("missing required skill: {path}").into());
    }
    let editorial: Vec<_> = expected
        .iter()
        .filter(|path| {
            SKILL_FILES[2..]
                .iter()
                .any(|skill| path.starts_with(skill.trim_end_matches("SKILL.md")))
        })
        .map(String::as_str)
        .collect();
    let writing = fs::read_to_string(local(root, "install/writing-skill-files.txt")?)?;
    if writing.lines().collect::<Vec<_>>() != editorial {
        return Err("editorial skill inventory does not match the local reference closure".into());
    }
    if entries.iter().cloned().collect::<BTreeSet<_>>() != expected {
        return Err("inventory does not match manifests, commands, and skills".into());
    }
    for entry in &entries {
        if !local(root, entry)?.is_file() {
            return Err(format!("inventory entry is not a file: {entry}").into());
        }
    }
    Ok(entries)
}

pub(crate) fn schemas(root: &Path) -> Result<Vec<String>> {
    let mut ids = BTreeSet::new();
    let mut paths = Vec::new();
    let count = files(&root.join("schemas"))?
        .iter()
        .filter(|p| p.to_string_lossy().ends_with(".schema.json"))
        .count();
    if count != SCHEMAS.len() {
        return Err("unexpected schema census".into());
    }
    for stem in SCHEMAS {
        let name = format!("schemas/{stem}.schema.json");
        let doc: Value = read_json(&local(root, &name)?)?;
        if doc["$schema"].as_str() != Some("https://json-schema.org/draft/2020-12/schema")
            || !ids.insert(
                doc["$id"]
                    .as_str()
                    .filter(|s| *s == format!("{stem}.schema.json") || s.starts_with("https://"))
                    .ok_or("schema $id does not identify its document")?
                    .to_owned(),
            )
        {
            return Err(format!("invalid schema draft or duplicate $id: {name}").into());
        }
        paths.push(name);
    }
    Ok(paths)
}

fn catalog_version_matches(name: &str, market: &Value, version: &str) -> bool {
    let entry = &market["plugins"][0];
    if name == CURSOR_MARKET {
        market["metadata"]["version"] == version && entry.get("version").is_none()
    } else {
        entry["version"] == version
    }
}

#[test]
fn cursor_keeps_catalog_versions_out_of_plugin_entries() {
    let version = env!("CARGO_PKG_VERSION");
    let mut catalog: Value =
        serde_json::from_str(include_str!("../../.cursor-plugin/marketplace.json")).unwrap();
    assert!(catalog_version_matches(CURSOR_MARKET, &catalog, version));
    assert!(!catalog_version_matches(CLAUDE_MARKET, &catalog, version));
    catalog["plugins"][0]["version"] = json!(version);
    assert!(!catalog_version_matches(CURSOR_MARKET, &catalog, version));
    assert!(catalog_version_matches(CLAUDE_MARKET, &catalog, version));
    catalog["plugins"][0]
        .as_object_mut()
        .unwrap()
        .remove("version");
    catalog["metadata"]["version"] = json!("0.0.0");
    assert!(!catalog_version_matches(CURSOR_MARKET, &catalog, version));
}

pub(crate) fn read_manifest(path: &Path) -> Result<Value> {
    if path.extension().is_some_and(|ext| ext == "yaml") {
        let text = fs::read_to_string(path)?;
        let mut map = serde_json::Map::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, val) = line
                .split_once(": ")
                .ok_or_else(|| format!("malformed YAML manifest line in {}", path.display()))?;
            let key = key.trim();
            if key.is_empty() || map.contains_key(key) {
                return Err(format!(
                    "invalid or duplicate YAML key '{key}' in {}",
                    path.display()
                )
                .into());
            }
            let parsed: Value = serde_json::from_str(val.trim())?;
            map.insert(key.to_owned(), parsed);
        }
        return Ok(Value::Object(map));
    }
    read_json(path)
}

pub(crate) fn plugins(root: &Path) -> Result<()> {
    let workspace: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
    let version = workspace["workspace"]["package"]["version"]
        .as_str()
        .ok_or("missing workspace version")?;
    let release = format!("  version: \"{version}\"");
    // The native pair shares the executable release; vendored skills retain their source versions.
    for skill in SKILL_FILES.into_iter().take(2) {
        let source = fs::read_to_string(local(root, skill)?)?;
        let mut header = source.lines();
        if header.next() != Some("---")
            || !header
                .take_while(|line| *line != "---")
                .any(|line| line == release)
        {
            return Err(format!("skill version mismatch: {skill}").into());
        }
    }
    let portable: Value = read_json(&local(root, "plugin.json")?)?;
    let description = portable["description"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("missing portable plugin description")?;
    for file in MANIFESTS {
        let doc: Value = read_manifest(&root.join(file))?;
        if doc["name"] != "numera-comic-colorizer"
            || doc["version"] != version
            || doc["license"] != LICENSE
            || doc["description"] != description
        {
            return Err(format!("plugin identity, version, or license mismatch: {file}").into());
        }
        let finds_all_skills = match file {
            "plugin.json" => doc["extensions"]["com.openai"]["skills"] == "./skills/",
            ".claude-plugin/plugin.json" => {
                let expected =
                    SKILL_FILES.map(|path| format!("./{}", path.trim_end_matches("SKILL.md")));
                doc["skills"] == json!(expected)
            }
            ".cursor-plugin/plugin.json" => {
                doc["skills"] == "./skills/"
                    && doc["author"]["name"] == portable["author"]["name"]
                    && doc["author"].get("url").is_none()
            }
            ".codex-plugin/plugin.json"
            | ".copilot-plugin/plugin.json"
            | ".kimi-plugin/plugin.json" => doc["skills"] == "./skills/",
            ".antigravity-plugin/plugin.json" => {
                doc.get("skills").is_none()
                    && doc.get("category").is_none()
                    && doc["$schema"] == "https://antigravity.google/schemas/v1/plugin.json"
            }
            ".devin-plugin/plugin.json" | "gemini-extension.json" | "qwen-extension.json" => {
                doc.get("skills").is_none()
            }
            ".hermes-plugin/plugin.yaml" => local(root, ".hermes-plugin/__init__.py")?.is_file(),
            ".muse-plugin/plugin.json" => {
                let entries = SKILL_FILES.map(|path| {
                    let id = path.split('/').nth(1).expect("static skill path");
                    json!({"id": id, "path": path})
                });
                doc["schemaVersion"] == 1
                    && doc["compat"]["manifestDir"] == ".muse-plugin"
                    && doc["capabilities"]["skills"] == json!(entries)
            }
            "package.json" => {
                doc["type"] == "module"
                    && doc["main"] == "./index.js"
                    && doc["pi"]["skills"] == json!(["./skills"])
                    && local(root, "index.js")?.is_file()
                    && local(root, ".opencode/v1.js")?.is_file()
            }
            _ => false,
        };
        if !finds_all_skills {
            return Err(format!("plugin skill discovery mismatch: {file}").into());
        }
        if let Some(paths) = doc.get("commands") {
            let paths = paths
                .as_array()
                .map_or_else(|| vec![paths], |entries| entries.iter().collect());
            for path in paths {
                let path = path.as_str().ok_or("manifest path is not a string")?;
                if !["./commands/", "commands/"].contains(&path) || !local(root, path)?.is_dir() {
                    return Err(format!("unexpected plugin commands path in {file}: {path}").into());
                }
            }
        }
    }
    let market: Value = read_json(&root.join(MARKET))?;
    let items = market["plugins"]
        .as_array()
        .ok_or("invalid marketplace entries")?;
    if market["version"] != version {
        return Err(format!("marketplace version mismatch: {MARKET}").into());
    }
    if items.len() != 1
        || items[0]["name"] != "numera-comic-colorizer"
        || items[0]["description"] != description
        || items[0]["source"]["source"] != "url"
        || items[0]["source"]["url"]
            != "https://github.com/KiaroSama/Numera-Comic-Colorizer-Skill.git"
    {
        return Err("marketplace does not point at the canonical colorizer plugin".into());
    }
    for name in [CLAUDE_MARKET, MUSE_MARKET, CURSOR_MARKET] {
        let market: Value = read_json(&local(root, name)?)?;
        let entries = market["plugins"]
            .as_array()
            .ok_or("missing marketplace entries")?;
        if entries.len() != 1
            || entries[0]["name"] != portable["name"]
            || entries[0]["source"] != "./"
            || !catalog_version_matches(name, &market, version)
            || entries[0]["description"] != description
            || market["name"] != "numera-comic-colorizer-skill"
            || (name == CLAUDE_MARKET
                && market["$schema"] != "https://code.claude.com/schemas/marketplace.json")
            || (name != CLAUDE_MARKET && market["owner"]["name"] != "KiaroSama")
        {
            return Err(format!("invalid marketplace manifest: {name}").into());
        }
    }
    if read_json::<Value>(&local(root, OPEN_CODE_CONFIG)?)?
        != json!({"$schema":"https://opencode.ai/config.json","skills":["./skills"]})
    {
        return Err("OpenCode configuration must declare the local skills directory only".into());
    }
    for guide in HOST_GUIDES {
        let text = fs::read_to_string(local(root, guide)?)?;
        if !SKILL_FILES
            .iter()
            .all(|p| text.contains(p.split('/').nth(1).unwrap()))
        {
            return Err(format!("host instructions must identify all skills: {guide}").into());
        }
    }
    for name in inventory(root)? {
        if name.ends_with("references/host-image-tools.md") {
            continue;
        }
        let text = fs::read_to_string(root.join(&name))?.to_ascii_lowercase();
        if [
            "revayat",
            "numera gen",
            "numera-gen",
            "generate_image",
            "edit_image",
            "localhost:",
            "127.0.0.1:",
            "gemini-",
            "gpt-image-",
            "imagen-",
        ]
        .iter()
        .any(|s| text.contains(s))
        {
            return Err(format!("unexpected upstream or provider identifier: {name}").into());
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Inputs {
    files: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Artifact {
    relpath: String,
    sha256: Sha256Digest,
}

pub(crate) fn exchange(root: &Path) -> Result<()> {
    crate::package::exchange_members(root)?;
    let root = local(root, "examples/host-exchange")?;
    let req: RenderJobRequest = read_json(&root.join("request.json"))?;
    let attempt: RenderAttempt = read_json(&root.join("attempt.json"))?;
    let result: RenderJobResult = read_json(&root.join("result.json"))?;
    let unknown: RenderJobResult = read_json(&root.join("outcome_unknown.json"))?;
    let inputs: Inputs = read_json(&root.join("inputs.json"))?;
    req.validate()?;
    result.validate_binding(&req, &attempt)?;
    unknown.validate_binding(&req, &attempt)?;
    if unknown.outcome != ResultOutcome::OutcomeUnknown
        || !unknown.artifacts.is_empty()
        || result.outcome != ResultOutcome::Succeeded
        || result.artifacts.is_empty()
    {
        return Err("exchange result does not match its fixture role".into());
    }
    let mut has_source = false;
    for item in inputs.files {
        let actual = Sha256Digest::from_file(local(&root, &item.relpath)?)?;
        if actual != item.sha256 {
            return Err(format!("exchange input digest differs: {}", item.relpath).into());
        }
        if item.relpath.starts_with("work/source/") && actual == req.source_sha256 {
            has_source = true;
        }
    }
    if !has_source {
        return Err("request source digest does not bind a declared source asset".into());
    }
    let work = local(&root, "work")?;
    for artifact in result.artifacts {
        let path = local(&work, artifact.relpath.as_str())?;
        if artifact.sha256 != Some(Sha256Digest::from_file(&path)?) {
            return Err("exchange result artifact digest differs".into());
        }
        if let (Some(w), Some(h)) = (artifact.width, artifact.height)
            && image::image_dimensions(path)? != (w, h)
        {
            return Err("exchange result artifact dimensions differ".into());
        }
    }
    for reference in req.references {
        if Sha256Digest::from_file(local(&work, reference.relpath.as_str())?)? != reference.sha256 {
            return Err("exchange reference digest differs".into());
        }
    }
    Ok(())
}

pub(crate) fn signing(root: &Path) -> Result<()> {
    let publisher: Value = read_json(&root.join("docs/signing/publisher.json"))?;
    if publisher["schema_version"] != 1
        || publisher["signature_algorithm"] != "rsa-pkcs1-v1_5-sha256"
        || !publisher["public_key_pem"]
            .as_str()
            .is_some_and(|s| s.starts_with("-----BEGIN PUBLIC KEY-----"))
    {
        return Err("invalid publisher metadata".into());
    }
    Ok(())
}

fn release_checks(script: &str, jobs: &str) -> Result<()> {
    // The workflow delegates run selection to the shell and job identity to jq.
    // Match executable lines, so comments or test fixtures cannot stand in for a check.
    let required = [
        "for workflow in dependency-audit.yml semgrep.yml ci.yml coverage.yml gitleaks.yml; do",
        r#"-f head_sha="$COMMIT_SHA" -f event=push -F per_page=100)"#,
        "refs=(main)",
        r#"ci.yml|coverage.yml|gitleaks.yml) refs+=("$tag") ;;"#,
        r#"for ref in "${refs[@]}"; do"#,
        "absent=reject",
        "if [[ $workflow == ci.yml ]]; then",
        "if [[ $ref == main ]]; then absent=allow; fi",
        r#"run=$(select_run "$ref" "$absent" <<< "$runs") || {"#,
        r#"gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run/jobs?filter=latest&per_page=100" |"#,
        r#"jq -e --arg mode "$mode" -f check-release-jobs.jq >/dev/null"#,
    ];
    let production = script
        .split_once("COMMIT_SHA=${1:?expected the exact release commit}")
        .ok_or("missing release commit argument")?
        .1;
    let verdict = [
        r#"and all(.jobs[]; .status == "completed" and"#,
        r#".conclusion == (if $mode == "coverage-tag" and .name == "Deploy the main coverage badge""#,
        r#"then "skipped" else "success" end));"#,
    ];
    if required
        .iter()
        .any(|line| !production.lines().any(|actual| actual.trim() == *line))
        || !script.contains(r#".head_branch == $ref and .event == "push" and .head_sha == $sha"#)
        || !script.contains(
            r#"max_by(.run_number) | select(.status == "completed" and .conclusion == "success")"#,
        )
        || !jobs.contains(r#"elif . == "gitleaks.yml" then ["Gitleaks secret scan"]"#)
        || !jobs.contains("([.jobs[].name] | sort) == ($expected | sort)")
        || !jobs
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .windows(verdict.len())
            .any(|lines| lines == verdict)
    {
        return Err("release checks must require successful push runs and their named jobs".into());
    }
    Ok(())
}

#[test]
fn release_verification_requires_both_pushes_and_named_security_jobs() {
    let script = include_str!("../../.github/scripts/check-release-scans.sh");
    let jobs = include_str!("../../.github/scripts/check-release-jobs.jq");
    release_checks(script, jobs).unwrap();
    for gate in [
        "gitleaks.yml",
        "coverage.yml",
        "semgrep.yml",
        "dependency-audit.yml",
        "$ref == main",
        "max_by(.run_number)",
        "check-release-jobs.jq",
        r#"for ref in "${refs[@]}""#,
        "runs/$run/jobs",
        ".head_sha == $sha",
    ] {
        assert!(
            release_checks(&script.replace(gate, "missing"), jobs).is_err(),
            "{gate}"
        );
    }
    let widened = jobs.replace(
        r#"if $mode == "coverage-tag""#,
        r#"if $mode == "gitleaks.yml" or $mode == "coverage-tag""#,
    );
    assert!(release_checks(script, &widened).is_err());
    for gate in [
        "Gitleaks secret scan",
        "($expected | sort)",
        "completed",
        "else \"success\"",
    ] {
        assert!(
            release_checks(script, &jobs.replace(gate, "missing")).is_err(),
            "{gate}"
        );
    }
}

fn release_source(workflow: &str) -> Result<()> {
    let workflow = workflow.replace("\r\n", "\n");
    let (trigger, resolve) = workflow
        .split_once("\njobs:\n  resolve:\n")
        .ok_or("missing release resolve job")?;
    let (resolve, jobs) = resolve
        .split_once("\n  sign_windows:\n")
        .ok_or("missing Windows signing job")?;
    let (windows, signed) = jobs
        .split_once("\n  sign_and_publish:\n")
        .ok_or("missing release publication job")?;
    let (publish, readback) = signed
        .split_once("\n  verify_publication:\n")
        .ok_or("missing independent release verification")?;
    let has_line = |job: &str, line: &str| job.lines().any(|actual| actual.trim() == line);
    let has_ref_override = |job: &str| job.lines().any(|actual| actual.trim().starts_with("ref:"));
    let expected_sha = "EXPECTED_SHA: ${{ needs.resolve.outputs.commit_sha }}";
    let fetch = "git fetch --no-tags --force origin \"refs/tags/${TAG}:refs/tags/${TAG}\"";
    let peel = "git rev-parse --verify \"refs/tags/${TAG}^{commit}\"";
    let check_head = "test \"$(git rev-parse HEAD)\" = \"$EXPECTED_SHA\"";
    if !has_line(readback, "needs: [resolve, sign_and_publish]")
        || !has_line(readback, expected_sha)
        || !has_line(readback, "contents: read")
        || !has_line(readback, "attestations: read")
        || !has_line(
            readback,
            "run: bash .github/scripts/verify-published-release.sh",
        )
        || readback.lines().any(|line| {
            let line = line.trim();
            line.starts_with("environment:")
                || line.ends_with(": write")
                || line.contains("secrets.")
        })
    {
        return Err(
            "verify public downloads outside the signing environment with read-only access".into(),
        );
    }
    if !has_line(trigger, "workflow_dispatch:")
        || has_line(trigger, "push:")
        || !has_line(resolve, fetch)
        || !has_line(resolve, &format!("COMMIT_SHA=$({peel})"))
        || !has_line(resolve, "HEAD_SHA=$(git rev-parse HEAD)")
        || !has_line(resolve, "test \"$HEAD_SHA\" = \"$COMMIT_SHA\"")
        || !has_line(
            resolve,
            "commit_sha: ${{ steps.source.outputs.commit_sha }}",
        )
        || !has_line(
            resolve,
            "git merge-base --is-ancestor \"$COMMIT_SHA\" origin/main",
        )
        || !has_line(
            resolve,
            r#"CI_RUN_ID=$(bash .github/scripts/check-release-scans.sh "$COMMIT_SHA" "$TAG")"#,
        )
        || !has_line(resolve, r#"[[ "$CI_RUN_ID" =~ ^[1-9][0-9]*$ ]]"#)
        || !has_line(windows, "needs: resolve")
        || !has_line(windows, "run: ./.github/scripts/windows-authenticode.ps1")
        || !has_line(publish, "needs: [resolve, sign_windows]")
        || [resolve, windows, publish, readback]
            .into_iter()
            .any(has_ref_override)
        || ![windows, publish].into_iter().all(|job| {
            has_line(job, "name: numera-signing")
                && has_line(job, expected_sha)
                && has_line(job, check_head)
                && has_line(job, fetch)
                && has_line(job, &format!("test \"$({peel})\" = \"$EXPECTED_SHA\""))
        })
    {
        return Err(
            "release workflow must verify CI and Gitleaks on the tag commit before protected signing".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn release_verification_rejects_a_branch_checkout_or_missing_tag_recheck() {
    let workflow = include_str!("../../.github/workflows/release.yml");
    release_source(workflow).unwrap();
    assert!(release_source(&workflow.replace("check-release-scans.sh", "missing")).is_err());
    let head_guard = "test \"$HEAD_SHA\" = \"$COMMIT_SHA\"";
    assert!(release_source(&workflow.replace(head_guard, "true")).is_err());
    assert!(
        release_source(&workflow.replacen(
            "persist-credentials: false",
            "ref: main\n          persist-credentials: false",
            2
        ))
        .is_err()
    );
    let signing_recheck =
        "test \"$(git rev-parse --verify \"refs/tags/${TAG}^{commit}\")\" = \"$EXPECTED_SHA\"";
    assert!(release_source(&workflow.replace(signing_recheck, "# tag check removed")).is_err());
    let readback = "run: bash .github/scripts/verify-published-release.sh";
    assert!(release_source(&workflow.replace(readback, "run: true")).is_err());
    assert!(
        release_source(&workflow.replace("attestations: read", "attestations: write")).is_err()
    );
    assert!(
        release_source(&workflow.replace(
            "  verify_publication:\n",
            "  verify_publication:\n    environment: numera-signing\n",
        ))
        .is_err()
    );
}

pub(crate) fn run(root: &Path, json_output: bool) -> Result<()> {
    let checked = crate::licenses::CheckedDependencies::check(root)?;
    run_checked(root, json_output, &checked)
}

pub(crate) fn run_checked(
    root: &Path,
    json_output: bool,
    checked: &crate::licenses::CheckedDependencies,
) -> Result<()> {
    let report = checked_json(root, checked)?;
    if json_output {
        emit(&report, None)?;
    } else {
        println!(
            "Verified {} plugin manifests, {} schemas, exchange files, policy, signing metadata, dependencies, and {} Rust files.",
            MANIFESTS.len(),
            report["schemas"],
            report["rust_files"]
        );
    }
    Ok(())
}

pub(crate) fn checked_json(
    root: &Path,
    _checked: &crate::licenses::CheckedDependencies,
) -> Result<Value> {
    plugins(root)?;
    release_source(&fs::read_to_string(
        root.join(".github/workflows/release.yml"),
    )?)?;
    release_checks(
        &fs::read_to_string(root.join(".github/scripts/check-release-scans.sh"))?,
        &fs::read_to_string(root.join(".github/scripts/check-release-jobs.jq"))?,
    )?;
    let schema_count = schemas(root)?.len();
    colorizer_review::QaPolicy::from_json(&fs::read(root.join("config/qa-policy.json"))?)?;
    exchange(root)?;
    signing(root)?;
    let mut source_files = 0;
    for folder in ["rust", "xtask/src"] {
        for path in files(&root.join(folder))? {
            if path.extension().is_some_and(|ext| ext == "rs") {
                source_files += 1;
                if fs::read_to_string(&path)?.lines().take(801).count() > 800 {
                    return Err(format!("Rust source exceeds 800 lines: {}", path.display()).into());
                }
            }
        }
    }
    Ok(
        json!({"verified":true,"plugin_manifests":MANIFESTS.len(),"schemas":schema_count,"rust_files":source_files}),
    )
}
