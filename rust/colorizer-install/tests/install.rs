#[path = "support/isolated.rs"]
mod isolated;

use std::fs;
use std::path::{Path, PathBuf};

use colorizer_install::{
    InstallError, InstallMode, InstallPlan, OWNERSHIP_MANIFEST, PluginFormat, apply_install,
    apply_uninstall, apply_update, default_install_path, plan_install,
};
use tempfile::TempDir;

#[path = "support/bundles.rs"]
mod bundles;

#[path = "support/lock_fixtures.rs"]
mod lock_fixtures;

#[path = "support/uninstall_policy.rs"]
mod uninstall_policy;

#[path = "support/missing_owned.rs"]
mod missing_owned;
#[path = "support/skill_headers.rs"]
mod skill_headers;
#[path = "support/unix_mode.rs"]
mod unix_mode;

struct Fixture {
    _temp: TempDir,
    source: PathBuf,
    target: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("Release with spaces – 漫画");
        let target = temp.path().join("Install here – رنگ آمیزی");
        fs::create_dir_all(&source).unwrap();
        Self {
            _temp: temp,
            source,
            target,
        }
    }

    fn plan(
        &self,
        mode: InstallMode,
        paths: &[&str],
        allow: bool,
    ) -> Result<InstallPlan, InstallError> {
        let assets: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
        plan_install(
            &self.source,
            &self.target,
            PluginFormat::ClaudeCode,
            mode,
            Some(&assets),
            allow,
        )
    }
}

fn write(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn install_writes_manifest_and_supports_spaces_and_unicode() {
    if !isolated::isolated_test("install_writes_manifest_and_supports_spaces_and_unicode") {
        return;
    }
    let fixture = Fixture::new();
    let name = "guide/章 one.md";
    write(&fixture.source, name, b"hello");
    let plan = fixture.plan(InstallMode::Install, &[name], false).unwrap();
    assert!(!fixture.target.exists(), "planning changed the target");
    let receipt = apply_install(&plan).unwrap();
    assert_eq!(receipt.installed, [name]);
    assert_eq!(fs::read(fixture.target.join(name)).unwrap(), b"hello");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.target.join(OWNERSHIP_MANIFEST)).unwrap())
            .unwrap();
    assert_eq!(manifest["files"][0]["ownership"], "numera-comic-colorizer");
    assert_eq!(
        manifest["files"][0]["sha256"],
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_eq!(default_install_path(Some(&fixture.target)), fixture.target);
}

#[test]
fn install_update_and_uninstall_preserve_revayat_files() {
    if !isolated::isolated_test("install_update_and_uninstall_preserve_revayat_files") {
        return;
    }
    let fixture = Fixture::new();
    let owned = "skills/numera/SKILL.md";
    let obsolete = "skills/numera/obsolete.md";
    let peers: [(&str, &[u8]); 3] = [
        (".revayat-comic-install.json", b"{\"revision\":2}"),
        ("skills/revayat-comic/SKILL.md", b"Revayat skill"),
        (
            "skills/numera/local-notes.txt",
            b"local file in shared directory",
        ),
    ];
    for (name, data) in peers {
        write(&fixture.target, name, data);
    }
    write(&fixture.source, owned, b"v1");
    write(&fixture.source, obsolete, b"old");
    apply_install(
        &fixture
            .plan(InstallMode::Install, &[owned, obsolete], false)
            .unwrap(),
    )
    .unwrap();
    assert_peers(&fixture.target, &peers);

    write(&fixture.source, owned, b"v2");
    let update = fixture.plan(InstallMode::Update, &[owned], false).unwrap();
    assert_eq!(apply_update(&update).unwrap().removed, [obsolete]);
    assert!(!fixture.target.join(obsolete).exists());
    assert_eq!(fs::read(fixture.target.join(owned)).unwrap(), b"v2");
    assert_peers(&fixture.target, &peers);

    fs::remove_dir_all(&fixture.source).unwrap();
    let uninstall = fixture.plan(InstallMode::Uninstall, &[], false).unwrap();
    assert_eq!(apply_uninstall(&uninstall).unwrap().removed, [owned]);
    assert!(!fixture.target.join(owned).exists());
    assert!(!fixture.target.join(OWNERSHIP_MANIFEST).exists());
    assert_eq!(fs::read_dir(&fixture.target).unwrap().count(), 2);
    assert_peers(&fixture.target, &peers);
}

fn assert_peers(root: &Path, peers: &[(&str, &[u8])]) {
    for (name, data) in peers {
        assert_eq!(fs::read(root.join(name)).unwrap(), *data, "{name}");
    }
}

#[test]
fn update_rechecks_modifications_and_override_is_owned_only() {
    if !isolated::isolated_test("update_rechecks_modifications_and_override_is_owned_only") {
        return;
    }
    let fixture = Fixture::new();
    let owned = "script.md";
    write(&fixture.source, owned, b"original");
    apply_install(&fixture.plan(InstallMode::Install, &[owned], false).unwrap()).unwrap();
    write(&fixture.source, owned, b"next version");
    let stale_plan = fixture.plan(InstallMode::Update, &[owned], false).unwrap();
    write(&fixture.target, owned, b"local edit");
    assert!(matches!(
        apply_update(&stale_plan),
        Err(InstallError::Conflicts(_))
    ));
    assert!(matches!(
        fixture.plan(InstallMode::Uninstall, &[], false),
        Err(InstallError::Conflicts(_))
    ));
    assert_eq!(fs::read(fixture.target.join(owned)).unwrap(), b"local edit");

    let peer = "revayat.md";
    write(&fixture.target, peer, b"peer");
    write(&fixture.source, peer, b"candidate");
    assert!(matches!(
        fixture.plan(InstallMode::Update, &[owned, peer], true),
        Err(InstallError::Conflicts(_))
    ));
    assert_eq!(fs::read(fixture.target.join(peer)).unwrap(), b"peer");
    apply_update(&fixture.plan(InstallMode::Update, &[owned], true).unwrap()).unwrap();
    assert_eq!(
        fs::read(fixture.target.join(owned)).unwrap(),
        b"next version"
    );
}

#[test]
fn inventory_rejects_invalid_or_reserved_paths_before_mutation() {
    if !isolated::isolated_test("inventory_rejects_invalid_or_reserved_paths_before_mutation") {
        return;
    }
    let fixture = Fixture::new();
    for path in [
        "../file.md",
        "nested/../file.md",
        "x//file.md",
        "./file.md",
        "C:/file.md",
        "/file.md",
        "x\\file.md",
        "x/NUL.txt",
        "x/alt:stream",
        OWNERSHIP_MANIFEST,
    ] {
        assert!(
            matches!(
                fixture.plan(InstallMode::Install, &[path], false),
                Err(InstallError::UnsafePath(_))
            ),
            "{path}"
        );
    }
    assert!(!fixture.target.exists());
}

#[test]
fn default_inventory_selects_only_the_requested_plugin_format() {
    if !isolated::isolated_test("default_inventory_selects_only_the_requested_plugin_format") {
        return;
    }
    let fixture = Fixture::new();
    let assets = [
        ".agents/plugins/marketplace.json",
        ".antigravity-plugin/plugin.json",
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        ".cursor-plugin/plugin.json",
        "plugin.json",
        "skills/numera/SKILL.md",
    ];
    for name in assets {
        write(&fixture.source, name, b"{}");
    }
    write(
        &fixture.source,
        "install/skill-files.txt",
        assets.join("\r\n").as_bytes(),
    );
    let plan = plan_install(
        &fixture.source,
        &fixture.target,
        PluginFormat::ClaudeCode,
        InstallMode::Install,
        None,
        false,
    )
    .unwrap();
    let receipt = apply_install(&plan).unwrap();
    assert_eq!(
        receipt.installed,
        [".claude-plugin/plugin.json", "skills/numera/SKILL.md"]
    );
    assert!(!fixture.target.join(".codex-plugin").exists());
}

#[test]
fn changed_package_is_rejected_before_update() {
    if !isolated::isolated_test("changed_package_is_rejected_before_update") {
        return;
    }
    let fixture = Fixture::new();
    write(&fixture.source, "skill.md", b"v1");
    apply_install(
        &fixture
            .plan(InstallMode::Install, &["skill.md"], false)
            .unwrap(),
    )
    .unwrap();
    let manifest = fs::read(fixture.target.join(OWNERSHIP_MANIFEST)).unwrap();
    write(&fixture.source, "skill.md", b"v2");
    let plan = fixture
        .plan(InstallMode::Update, &["skill.md"], false)
        .unwrap();
    write(&fixture.source, "skill.md", b"replaced after planning");
    assert!(apply_update(&plan).is_err());
    assert_eq!(fs::read(fixture.target.join("skill.md")).unwrap(), b"v1");
    assert_eq!(
        fs::read(fixture.target.join(OWNERSHIP_MANIFEST)).unwrap(),
        manifest
    );
}

const COLOR: &str = "skills/numera-comic-colorizer/SKILL.md";
const SHEETS: &str = "skills/numera-comic-colorizer-character-sheets/SKILL.md";

fn skill_document(path: &str, body: &[u8]) -> Vec<u8> {
    if [COLOR, SHEETS].contains(&path) {
        let name = path
            .trim_start_matches("skills/")
            .trim_end_matches("/SKILL.md");
        let mut document =
            format!("---\nname: {name}\ndescription: Test skill\n---\n").into_bytes();
        document.extend_from_slice(body);
        document
    } else {
        body.to_vec()
    }
}

fn write_document(root: &Path, path: &str, body: &[u8]) {
    write(root, path, &skill_document(path, body));
}

#[test]
fn every_host_has_both_skills_and_only_its_own_entry_points() {
    if !isolated::isolated_test("every_host_has_both_skills_and_only_its_own_entry_points") {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let payload = Fixture::new();
    let inventory = "install/skill-files.txt";
    let paths = fs::read_to_string(root.join(inventory)).unwrap();
    write(&payload.source, inventory, paths.as_bytes());
    for file in paths.lines() {
        write(&payload.source, file, &fs::read(root.join(file)).unwrap());
    }
    for format in PluginFormat::SKILL_FORMATS {
        let fixture = Fixture::new();
        let target = &fixture.target;
        write(target, "skills/other/SKILL.md", b"foreign");
        let plan = |mode| plan_install(&payload.source, target, format, mode, None, false).unwrap();
        let receipt = apply_install(&plan(InstallMode::Install)).unwrap();
        for file in [COLOR, SHEETS] {
            assert_eq!(
                fs::read(target.join(file)).unwrap(),
                fs::read(root.join(file)).unwrap()
            );
        }
        let mut loaders: Vec<_> = receipt
            .installed
            .iter()
            .filter(|file| !file.starts_with("commands/") && !file.starts_with("skills/"))
            .map(String::as_str)
            .collect();
        loaders.sort_unstable();
        use PluginFormat::*;
        let expected: &[&str] = match format {
            AgentPlugins => &[".agents/plugins/marketplace.json", "plugin.json"],
            AgentBundle => &["plugin.json"],
            ClaudeCode => &[
                ".claude-plugin/marketplace.json",
                ".claude-plugin/plugin.json",
            ],
            Codex => &[".codex-plugin/plugin.json"],
            Cursor => &[
                ".cursor-plugin/marketplace.json",
                ".cursor-plugin/plugin.json",
            ],
            Antigravity => &[".antigravity-plugin/plugin.json"],
            Copilot => &[
                "com.github.copilot/commands/colorize.md",
                "com.github.copilot/commands/qa.md",
                "com.github.copilot/commands/references.md",
                "com.github.copilot/commands/repair.md",
                "com.github.copilot/commands/resume.md",
                "plugin.json",
            ],
            Devin => &[".devin-plugin/plugin.json"],
            Hermes => &["__init__.py", "plugin.yaml"],
            Kimi => &[".kimi-plugin/plugin.json"],
            Kiro => &["dev.kiro/INSTRUCTIONS.md", "plugin.json"],
            Muse => &[
                ".claude-plugin/marketplace.json",
                ".muse-plugin/plugin.json",
            ],
            Gemini => &["gemini-extension.json"],
            Qwen => &["qwen-extension.json"],
            Pi => &["index.js", "package.json"],
            OpenCode => &[".opencode/v1.js", "index.js", "package.json"],
            OpenCodeConfig => &[".opencode/opencode.json"],
            SkillsOnly => &[],
            DirectSkills | PortableBinary => panic!("unexpected plugin layout"),
        };
        assert_eq!(loaders, expected, "{format:?}");
        if format == Copilot {
            assert_eq!(
                fs::read(target.join("plugin.json")).unwrap(),
                fs::read(root.join(".copilot-plugin/plugin.json")).unwrap()
            );
            for &file in &expected[..expected.len() - 1] {
                assert_eq!(
                    fs::read(target.join(file)).unwrap(),
                    fs::read(root.join(file)).unwrap()
                );
            }
        }
        if matches!(
            format,
            SkillsOnly | AgentBundle | Kiro | Qwen | OpenCodeConfig
        ) {
            assert!(!target.join("commands").exists());
        }
        apply_update(&plan(InstallMode::Update)).unwrap();
        apply_uninstall(&plan(InstallMode::Uninstall)).unwrap();
        assert_eq!(
            fs::read(target.join("skills/other/SKILL.md")).unwrap(),
            b"foreign"
        );
        for file in receipt.installed {
            assert!(!target.join(file).exists());
        }
    }
}

#[test]
fn native_host_rejects_an_incomplete_bundle_and_rechecks_mapped_sources() {
    if !isolated::isolated_test(
        "native_host_rejects_an_incomplete_bundle_and_rechecks_mapped_sources",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let source = &fixture.source;
    let target = &fixture.target;
    let entry = ".hermes-plugin/__init__.py";
    let manifest = ".hermes-plugin/plugin.yaml";
    let inventory = "install/skill-files.txt";
    let files = [COLOR, SHEETS, manifest, entry];
    for file in files {
        write_document(source, file, file.as_bytes());
    }
    let plan = || {
        plan_install(
            source,
            target,
            PluginFormat::Hermes,
            InstallMode::Install,
            None,
            false,
        )
    };
    for omitted in files {
        let paths = files
            .into_iter()
            .filter(|path| *path != omitted)
            .collect::<Vec<_>>();
        write(source, inventory, paths.join("\n").as_bytes());
        assert!(plan().is_err());
        assert!(!target.exists());
    }
    write(source, inventory, files.join("\n").as_bytes());
    let pending = plan().unwrap();
    write(source, entry, b"changed after planning");
    assert!(apply_install(&pending).is_err());
    assert!(!target.join("__init__.py").exists());
    write(source, entry, b"restored");
    apply_install(&plan().unwrap()).unwrap();
    assert_eq!(fs::read(target.join("__init__.py")).unwrap(), b"restored");
    assert!(!target.join(".hermes-plugin").exists());
}

#[test]
fn a_broken_inventory_cannot_remove_modern_skills_or_linked_guides() {
    if !isolated::isolated_test("a_broken_inventory_cannot_remove_modern_skills_or_linked_guides") {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = "install/skill-files.txt";
    let guide = "skills/numera-comic-colorizer/references/recovery.md";
    let inventory = fs::read_to_string(root.join(list)).unwrap();
    let bundle = Fixture::new();
    for name in inventory.lines() {
        write(&bundle.source, name, &fs::read(root.join(name)).unwrap());
    }
    for format in PluginFormat::SKILL_FORMATS
        .into_iter()
        .chain([PluginFormat::DirectSkills])
    {
        let target = bundle.target.join(format!("{format:?}"));
        let plan = |mode| plan_install(&bundle.source, &target, format, mode, None, false);
        write(&bundle.source, list, inventory.as_bytes());
        apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
        write(&target, "personal.txt", b"untouched");
        let manifest = fs::read(target.join(OWNERSHIP_MANIFEST)).unwrap();
        let omissions = [vec![COLOR], vec![SHEETS], vec![COLOR, SHEETS]]
            .into_iter()
            .chain(
                inventory
                    .lines()
                    .filter(|name| name.contains("/references/"))
                    .map(|name| vec![name]),
            );
        for missing in omissions {
            let broken = inventory
                .lines()
                .filter(|row| !missing.contains(row))
                .collect::<Vec<_>>()
                .join("\n");
            write(&bundle.source, list, broken.as_bytes());
            assert!(plan(InstallMode::Update).is_err(), "{format:?} {missing:?}");
            assert_eq!(fs::read(target.join(OWNERSHIP_MANIFEST)).unwrap(), manifest);
            for name in [COLOR, SHEETS, guide].into_iter().chain(missing) {
                let installed = if format == PluginFormat::DirectSkills {
                    name.strip_prefix("skills/").unwrap()
                } else {
                    name
                };
                assert_eq!(
                    fs::read(target.join(installed)).unwrap(),
                    fs::read(root.join(name)).unwrap()
                );
            }
        }
        write(&bundle.source, list, inventory.as_bytes());
        apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
        apply_uninstall(&plan(InstallMode::Uninstall).unwrap()).unwrap();
        assert_eq!(fs::read(target.join("personal.txt")).unwrap(), b"untouched");
    }
}

#[test]
fn a_legacy_manifest_cannot_downgrade_a_modern_target() {
    if !isolated::isolated_test("a_legacy_manifest_cannot_downgrade_a_modern_target") {
        return;
    }
    let f = Fixture::new();
    let list = "install/skill-files.txt";
    let loader = ".codex-plugin/plugin.json";
    let guide = "skills/numera-comic-colorizer/references/recovery.md";
    write(&f.source, loader, b"{}");
    write_document(&f.source, COLOR, b"[Resume](references/recovery.md#review)");
    write_document(&f.source, SHEETS, b"Character sheets");
    let plan = |mode| plan_install(&f.source, &f.target, PluginFormat::Codex, mode, None, false);
    let modern = format!("{loader}\n{COLOR}\n{SHEETS}\n");
    write(&f.source, list, modern.as_bytes());
    assert!(plan(InstallMode::Install).is_err());
    write(&f.source, guide, b"Recovery");
    write(&f.source, list, format!("{modern}{guide}\n").as_bytes());
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
    fs::remove_dir_all(f.source.join("skills")).unwrap();
    write(&f.source, list, loader.as_bytes());
    assert!(plan(InstallMode::Update).is_err());
    assert_eq!(fs::read(f.target.join(guide)).unwrap(), b"Recovery");
}

#[test]
fn markdown_destinations_are_checked_independently_of_titles_and_formatting() {
    if !isolated::isolated_test(
        "markdown_destinations_are_checked_independently_of_titles_and_formatting",
    ) {
        return;
    }
    let f = Fixture::new();
    let list = "install/skill-files.txt";
    let target = &f.target;
    let plan = |mode| {
        plan_install(
            &f.source,
            target,
            PluginFormat::SkillsOnly,
            mode,
            None,
            false,
        )
    };
    write_document(
        &f.source,
        SHEETS,
        b"[Main](../numera-comic-colorizer/SKILL.md)",
    );
    for (name, link) in [
        (
            "recovery.md",
            r#"[Resume](references/recovery.md "Recovery")"#,
        ),
        ("recovery.md", "[Resume](<references/recovery.md>)"),
        (
            "recovery.md",
            r#"[Resume](  <references/recovery.md#again> "Recovery" )"#,
        ),
        (
            "recovery.md",
            "[Resume][how]\n\n[how]: references/recovery.md 'Recovery'",
        ),
        ("recovery.md", "[Resume](references/recovery.md\n  'Title')"),
        (
            "guide with spaces.md",
            "[Read](<references/guide with spaces.md> 'Title')",
        ),
        (
            "guide with spaces.md",
            "[Read](references/guide%20with%20spaces.md)",
        ),
        ("page(2).md", "[Page](references/page(2).md 'Next')"),
        (
            "recovery.md",
            "[Resume](./references/recovery.md?view=1#retry)",
        ),
    ] {
        let guide = format!("skills/numera-comic-colorizer/references/{name}");
        let skill =
            format!("{link}\n\n[Remote](https://example.org/read.md)\n\n`[Example](example.md)`");
        write_document(&f.source, COLOR, skill.as_bytes());
        write(&f.source, &guide, b"Restore");
        let pair = format!("{COLOR}\n{SHEETS}\n");
        write(&f.source, list, format!("{pair}{guide}\n").as_bytes());
        apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
        apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
        let before = fs::read(target.join(OWNERSHIP_MANIFEST)).unwrap();
        write(&f.source, list, pair.as_bytes());
        assert!(plan(InstallMode::Update).is_err(), "{link}");
        assert_eq!(fs::read(target.join(&guide)).unwrap(), b"Restore");
        assert_eq!(fs::read(target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
        apply_uninstall(&plan(InstallMode::Uninstall).unwrap()).unwrap();
    }
}

#[test]
fn skill_links_require_exact_markdown_files_but_ignore_other_assets() {
    if !isolated::isolated_test("skill_links_require_exact_markdown_files_but_ignore_other_assets")
    {
        return;
    }
    let f = Fixture::new();
    let plan = || {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::SkillsOnly,
            InstallMode::Install,
            None,
            false,
        )
    };
    let nested = "skills/numera-comic-colorizer/guide.md/one.md";
    write_document(&f.source, SHEETS, b"Sheets");
    write(&f.source, nested, b"Guide");
    write(
        &f.source,
        "install/skill-files.txt",
        format!("{COLOR}\n{SHEETS}\n{nested}\n").as_bytes(),
    );
    write_document(&f.source, COLOR, b"[Guide](guide.md)");
    assert!(matches!(
        plan(),
        Err(InstallError::MissingGuide { destination, .. })
            if destination == "skills/numera-comic-colorizer/guide.md"
    ));
    write_document(
        &f.source,
        COLOR,
        b"[Guide](guide.md/one.md) ![Preview](missing.png) [More](absent/)",
    );
    assert!(plan().is_ok());
}

#[cfg(feature = "verification")]
mod portable_guides {
    use colorizer_install::verify_package_links;
    use std::collections::BTreeSet;

    #[test]
    fn directory_links_resolve_at_the_archive_root_and_below_it() {
        let entries = BTreeSet::from(["README.md", "docs/guide.md", "docs/章 one/page.png"]);
        for (file, links) in [
            (
                "README.md",
                "[Here](.) [Here](./) [Docs](docs) [Docs](docs/.)",
            ),
            (
                "docs/guide.md",
                "[Here](.) [Here](./) [Root](..) [Root](../)",
            ),
            (
                "docs/guide.md",
                "[Here](%2E#intro) [Pages](章%20one/?view=all)",
            ),
        ] {
            assert!(
                verify_package_links(file, links, &entries).is_ok(),
                "{file} {links}"
            );
        }
    }

    #[test]
    fn directories_require_a_safe_file_below_the_exact_path() {
        let mut entries = BTreeSet::from(["docs/guide.md", "docs/artwork/page.png", "docs/art/"]);
        let file = "docs/guide.md";
        for link in ["art", "art/", "art/.", "guide.md/", "guide.md/."] {
            assert!(
                verify_package_links(file, &format!("[Open]({link})"), &entries).is_err(),
                "{link}"
            );
        }
        entries.insert("docs/art/../elsewhere.png");
        assert!(verify_package_links(file, "[Art](art/)", &entries).is_err());
        entries.insert("docs/art/subfolder/page.png");
        assert!(verify_package_links(file, "[Art](art) [Art](art/)", &entries).is_ok());
        let empty = BTreeSet::from(["", "docs/", "../outside"]);
        assert!(verify_package_links("README.md", "[Root](./)", &empty).is_err());
    }

    #[test]
    fn directory_normalization_cannot_escape_or_hide_unsafe_segments() {
        let entries = BTreeSet::from(["README.md", "docs/guide.md"]);
        for link in [
            "../..",
            "../../docs/",
            "%2e%2e/%2e%2e/docs/",
            "/",
            "%2Fdocs/",
            "C:/docs/",
            "NUL/../",
            "%5C/../",
            ".//../",
        ] {
            let result =
                verify_package_links("docs/guide.md", &format!("[Open]({link})"), &entries);
            assert!(result.is_err(), "{link}");
        }
    }
}

#[test]
fn changing_a_validated_document_cannot_retire_its_guide_during_update() {
    if !isolated::isolated_test(
        "changing_a_validated_document_cannot_retire_its_guide_during_update",
    ) {
        return;
    }
    let f = Fixture::new();
    let guide = "skills/numera-comic-colorizer/references/recovery.md";
    let list = "install/skill-files.txt";
    let pair = format!("{COLOR}\n{SHEETS}\n");
    let plan = |mode| {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::SkillsOnly,
            mode,
            None,
            false,
        )
        .unwrap()
    };
    write_document(&f.source, COLOR, b"[Original](references/recovery.md)");
    write_document(&f.source, SHEETS, b"Sheets");
    write(&f.source, guide, b"Recovery");
    write(&f.source, list, format!("{pair}{guide}\n").as_bytes());
    apply_install(&plan(InstallMode::Install)).unwrap();
    let manifest = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();

    // A genuine retirement is allowed only with the exact document that dropped the link.
    let replacement = "New instructions for 章\r\n".as_bytes();
    write_document(&f.source, COLOR, replacement);
    write(&f.source, list, pair.as_bytes());
    let update = plan(InstallMode::Update);
    write_document(&f.source, COLOR, b"[Replacement](references/recovery.md)");
    assert!(matches!(
        apply_update(&update),
        Err(InstallError::Changed(_))
    ));
    assert_eq!(
        fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(),
        manifest
    );
    assert_eq!(
        fs::read(f.target.join(COLOR)).unwrap(),
        skill_document(COLOR, b"[Original](references/recovery.md)")
    );
    assert_eq!(fs::read(f.target.join(guide)).unwrap(), b"Recovery");

    write_document(&f.source, COLOR, replacement);
    apply_update(&update).unwrap();
    assert_eq!(
        fs::read(f.target.join(COLOR)).unwrap(),
        skill_document(COLOR, replacement)
    );
    assert!(!f.target.join(guide).exists());
}
