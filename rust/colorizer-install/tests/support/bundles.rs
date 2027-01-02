use super::*;

const LIST: &str = "install/skill-files.txt";
const CLAUDE: &str = ".claude-plugin/plugin.json";
const CODEX: &str = ".codex-plugin/plugin.json";
const CLAUDE_INDEX: &str = ".claude-plugin/marketplace.json";
const AGENT_INDEX: &str = ".agents/plugins/marketplace.json";

fn loader(f: &Fixture, file: &str, version: &str) {
    let json = serde_json::json!({"name":"numera-comic-colorizer","version":version});
    write(&f.source, file, json.to_string().as_bytes());
}

fn current_files(f: &Fixture, entries: &[&str]) -> String {
    let mut names = entries.to_vec();
    for path in include_str!("../../../../install/skill-files.txt")
        .lines()
        .filter(|p| p.starts_with("commands/"))
    {
        if !names.contains(&path) {
            write(&f.source, path, b"Command");
            names.push(path);
        }
    }
    names.join("\n")
}

#[test]
fn missing_catalog_or_shipped_command_cannot_remove_an_installed_asset() {
    if !super::isolated::isolated_test(
        "bundles::missing_catalog_or_shipped_command_cannot_remove_an_installed_asset",
    ) {
        return;
    }
    for (format, entry, asset) in [
        (PluginFormat::AgentPlugins, "plugin.json", AGENT_INDEX),
        (PluginFormat::ClaudeCode, CLAUDE, CLAUDE_INDEX),
        (
            PluginFormat::Cursor,
            ".cursor-plugin/plugin.json",
            ".cursor-plugin/marketplace.json",
        ),
        (PluginFormat::Codex, CODEX, "commands/resume.md"),
        (
            PluginFormat::Antigravity,
            ".antigravity-plugin/plugin.json",
            "commands/repair.md",
        ),
    ] {
        let f = Fixture::new();
        let plan = |mode| plan_install(&f.source, &f.target, format, mode, None, false);
        loader(&f, entry, env!("CARGO_PKG_VERSION"));
        let complete = current_files(&f, &[entry, COLOR, SHEETS, asset]);
        for name in [COLOR, SHEETS, asset] {
            write_document(&f.source, name, b"keep");
        }
        let broken = complete
            .lines()
            .filter(|line| *line != asset)
            .collect::<Vec<_>>()
            .join("\n");
        write(&f.source, LIST, complete.as_bytes());
        apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
        let before = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
        write(&f.source, LIST, broken.as_bytes());
        for missing_file in [false, true] {
            if missing_file {
                fs::remove_file(f.source.join(asset)).unwrap();
            }
            assert!(plan(InstallMode::Update).is_err(), "{asset}");
            assert_eq!(fs::read(f.target.join(asset)).unwrap(), b"keep");
            assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
        }
        write(&f.source, LIST, complete.as_bytes());
        write(&f.source, asset, b"changed");
        apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
        assert_eq!(fs::read(f.target.join(asset)).unwrap(), b"changed");
    }
}

#[test]
fn published_single_skill_layout_upgrades_but_cannot_replace_the_pair() {
    if !super::isolated::isolated_test(
        "bundles::published_single_skill_layout_upgrades_but_cannot_replace_the_pair",
    ) {
        return;
    }
    let f = Fixture::new();
    let plan = |mode| {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::ClaudeCode,
            mode,
            None,
            false,
        )
    };
    let guide = "skills/numera-comic-colorizer/references/recovery.md";
    let legacy = [CLAUDE, COLOR, guide].join("\n");
    write_document(&f.source, COLOR, b"[Guide](references/recovery.md)");
    write(&f.source, guide, b"Recovery");
    write(&f.source, LIST, legacy.as_bytes());
    loader(&f, CLAUDE, "1.0.4");
    let install = plan(InstallMode::Install).unwrap();
    loader(&f, CLAUDE, "1.0.5");
    assert!(plan(InstallMode::Install).is_err());
    assert!(matches!(
        apply_install(&install),
        Err(InstallError::Changed(_))
    ));
    loader(&f, CLAUDE, "1.0.4");
    apply_install(&install).unwrap();
    assert!(!f.target.join(SHEETS).exists());
    loader(&f, CLAUDE, "1.0.5");
    write_document(&f.source, SHEETS, b"Sheets");
    write(&f.source, CLAUDE_INDEX, b"{}");
    write(
        &f.source,
        LIST,
        format!("{legacy}\n{SHEETS}\n{CLAUDE_INDEX}").as_bytes(),
    );
    apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
    let before = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
    loader(&f, CLAUDE, "1.0.4");
    for name in [SHEETS, CLAUDE_INDEX] {
        fs::remove_file(f.source.join(name)).unwrap();
    }
    write(&f.source, LIST, legacy.as_bytes());
    assert!(plan(InstallMode::Update).is_err());
    assert_eq!(
        fs::read(f.target.join(SHEETS)).unwrap(),
        skill_document(SHEETS, b"Sheets")
    );
    assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
}

#[test]
fn versioned_host_manifest_cannot_stand_in_for_a_complete_bundle() {
    if !super::isolated::isolated_test(
        "bundles::versioned_host_manifest_cannot_stand_in_for_a_complete_bundle",
    ) {
        return;
    }
    let f = Fixture::new();
    write(&f.source, LIST, CODEX.as_bytes());
    for version in ["1.0.4", "1.0.5", "1.2.2", env!("CARGO_PKG_VERSION")] {
        loader(&f, CODEX, version);
        assert!(
            plan_install(
                &f.source,
                &f.target,
                PluginFormat::Codex,
                InstallMode::Install,
                None,
                false
            )
            .is_err()
        );
        assert!(!f.target.exists());
    }
}

#[test]
fn diagnostics_name_the_referring_skill_and_resolved_relative_guide() {
    if !super::isolated::isolated_test(
        "bundles::diagnostics_name_the_referring_skill_and_resolved_relative_guide",
    ) {
        return;
    }
    let f = Fixture::new();
    write(&f.source, LIST, [COLOR, SHEETS].join("\n").as_bytes());
    write_document(
        &f.source,
        COLOR,
        b"[Resume](references/recovery%20plan.md#here)",
    );
    write_document(&f.source, SHEETS, b"Sheets");
    let err = plan_install(
        &f.source,
        &f.target,
        PluginFormat::SkillsOnly,
        InstallMode::Install,
        None,
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains(COLOR) && err.contains("references/recovery plan.md"));
    assert!(!err.contains(&*f.source.to_string_lossy()));
}

#[test]
fn missing_new_loaders_leave_the_last_installation_in_place() {
    if !super::isolated::isolated_test(
        "bundles::missing_new_loaders_leave_the_last_installation_in_place",
    ) {
        return;
    }
    for (format, entry, asset) in [
        (
            PluginFormat::Kiro,
            "plugin.json",
            "dev.kiro/INSTRUCTIONS.md",
        ),
        (PluginFormat::AgentBundle, "plugin.json", "plugin.json"),
        (
            PluginFormat::Qwen,
            "qwen-extension.json",
            "qwen-extension.json",
        ),
        (
            PluginFormat::OpenCodeConfig,
            ".opencode/opencode.json",
            ".opencode/opencode.json",
        ),
    ] {
        let f = Fixture::new();
        let plan = |mode| plan_install(&f.source, &f.target, format, mode, None, false);
        let mut rows = vec![entry, COLOR, SHEETS];
        if asset != entry {
            rows.push(asset);
        }
        for name in &rows {
            write_document(&f.source, name, b"{}");
        }
        let complete = rows.join("\n");
        write(&f.source, LIST, complete.as_bytes());
        apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
        let before = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
        rows.retain(|n| *n != asset);
        write(&f.source, LIST, rows.join("\n").as_bytes());
        assert!(plan(InstallMode::Update).is_err());
        assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
        assert_eq!(fs::read(f.target.join(asset)).unwrap(), b"{}");
        write(&f.source, LIST, complete.as_bytes());
        apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
        apply_uninstall(&plan(InstallMode::Uninstall).unwrap()).unwrap();
    }
}

#[test]
fn preview_reports_a_retired_guide_without_deleting_it() {
    if !super::isolated::isolated_test(
        "bundles::preview_reports_a_retired_guide_without_deleting_it",
    ) {
        return;
    }
    let f = Fixture::new();
    let mode = PluginFormat::DirectSkills;
    let guide = "skills/numera-comic-colorizer/references/old.md";
    for name in [COLOR, SHEETS, guide] {
        write_document(&f.source, name, b"Guide");
    }
    write(
        &f.source,
        LIST,
        [COLOR, SHEETS, guide].join("\n").as_bytes(),
    );
    apply_install(
        &plan_install(
            &f.source,
            &f.target,
            mode,
            InstallMode::Install,
            None,
            false,
        )
        .unwrap(),
    )
    .unwrap();
    write(&f.source, LIST, [COLOR, SHEETS].join("\n").as_bytes());
    let preview = colorizer_install::preview_install(
        &f.source,
        &f.target,
        Some(mode),
        InstallMode::Update,
        false,
    )
    .unwrap();
    let dest = guide.trim_start_matches("skills/");
    assert_eq!(preview.remove, [dest]);
    assert!(preview.write.is_empty());
    assert_eq!(fs::read(f.target.join(dest)).unwrap(), b"Guide");
}

#[test]
fn muse_moves_the_catalog_only_after_the_destination_is_available() {
    if !super::isolated::isolated_test(
        "bundles::muse_moves_the_catalog_only_after_the_destination_is_available",
    ) {
        return;
    }
    let f = Fixture::new();
    let format = PluginFormat::Muse;
    let entry = ".muse-plugin/plugin.json";
    let catalog = ".muse-plugin/marketplace.json";
    let paths = [entry, catalog, COLOR, SHEETS];
    for path in paths {
        write_document(&f.source, path, path.as_bytes());
    }
    write(&f.source, LIST, paths.join("\n").as_bytes());
    let plan = |mode, files: Option<&[String]>| {
        plan_install(&f.source, &f.target, format, mode, files, false)
    };
    // Explicit paths preserve the layout installed by 1.2.2.
    let old = paths.map(str::to_owned);
    apply_install(&plan(InstallMode::Install, Some(&old)).unwrap()).unwrap();
    let before = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
    let destination = f.target.join(CLAUDE_INDEX);
    write(&f.target, CLAUDE_INDEX, b"user catalog");
    assert!(matches!(
        plan(InstallMode::Update, None),
        Err(InstallError::Conflicts(_))
    ));
    assert_eq!(fs::read(&destination).unwrap(), b"user catalog");
    assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
    assert!(f.target.join(catalog).is_file());
    fs::remove_file(&destination).unwrap();
    let preview = colorizer_install::preview_install(
        &f.source,
        &f.target,
        Some(format),
        InstallMode::Update,
        false,
    )
    .unwrap();
    assert_eq!(preview.write, [CLAUDE_INDEX]);
    assert_eq!(preview.remove, [catalog]);
    assert!(!destination.exists());
    let pending = plan(InstallMode::Update, None).unwrap();
    write(&f.source, catalog, b"changed after planning");
    assert!(apply_update(&pending).is_err());
    assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), before);
    assert!(f.target.join(catalog).is_file());
    assert!(!destination.exists());
    write(&f.source, catalog, b"new catalog");
    apply_update(&plan(InstallMode::Update, None).unwrap()).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"new catalog");
    assert!(!f.target.join(catalog).exists());
    for path in [entry, COLOR, SHEETS] {
        assert_eq!(
            fs::read(f.target.join(path)).unwrap(),
            skill_document(path, path.as_bytes())
        );
    }
    apply_uninstall(&plan(InstallMode::Uninstall, None).unwrap()).unwrap();
    assert!(!destination.exists());
}

#[test]
fn cursor_catalog_is_required_only_after_its_first_release() {
    if !super::isolated::isolated_test(
        "bundles::cursor_catalog_is_required_only_after_its_first_release",
    ) {
        return;
    }
    let f = Fixture::new();
    let plugin = ".cursor-plugin/plugin.json";
    let market = ".cursor-plugin/marketplace.json";
    let plan = |mode| {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::Cursor,
            mode,
            None,
            false,
        )
    };
    for name in [COLOR, SHEETS] {
        write_document(&f.source, name, b"Installed");
    }
    loader(&f, plugin, "1.2.2");
    write(
        &f.source,
        LIST,
        [plugin, COLOR, SHEETS].join("\n").as_bytes(),
    );
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
    loader(&f, plugin, env!("CARGO_PKG_VERSION"));
    let current = current_files(&f, &[plugin, COLOR, SHEETS]);
    write(&f.source, LIST, current.as_bytes());
    assert!(plan(InstallMode::Update).is_err());
    write(&f.source, market, b"{}");
    write(&f.source, LIST, format!("{current}\n{market}").as_bytes());
    apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
    assert!(f.target.join(market).is_file());
}

#[test]
fn copilot_upgrades_legacy_skills_and_protects_the_command_set() {
    if !super::isolated::isolated_test(
        "bundles::copilot_upgrades_legacy_skills_and_protects_the_command_set",
    ) {
        return;
    }
    let f = Fixture::new();
    let plugin = ".copilot-plugin/plugin.json";
    let plan = |mode| {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::Copilot,
            mode,
            None,
            false,
        )
    };
    for file in [COLOR, SHEETS] {
        write_document(&f.source, file, b"Existing skill");
    }
    let legacy = [plugin, COLOR, SHEETS].join("\n");
    loader(&f, plugin, "1.2.4");
    write(&f.source, LIST, legacy.as_bytes());
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();

    let commands: Vec<_> = include_str!("../../../../install/skill-files.txt")
        .lines()
        .filter(|path| path.starts_with("com.github.copilot/commands/"))
        .collect();
    assert_eq!(commands.len(), 5);
    loader(&f, plugin, env!("CARGO_PKG_VERSION"));
    for path in &commands {
        write_document(&f.source, path, path.as_bytes());
    }
    write(
        &f.source,
        LIST,
        format!("{legacy}\n{}", commands[..4].join("\n")).as_bytes(),
    );
    assert!(plan(InstallMode::Update).is_err());
    assert!(!f.target.join(commands[0]).exists());

    write(
        &f.source,
        LIST,
        format!("{legacy}\n{}", commands.join("\n")).as_bytes(),
    );
    apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
    for path in &commands {
        assert_eq!(
            fs::read(f.target.join(path)).unwrap(),
            skill_document(path, path.as_bytes())
        );
    }
    loader(&f, plugin, "1.2.4");
    for path in &commands {
        fs::remove_file(f.source.join(path)).unwrap();
    }
    write(&f.source, LIST, legacy.as_bytes());
    assert!(plan(InstallMode::Update).is_err());
    for path in &commands {
        assert!(f.target.join(path).is_file());
    }
    apply_uninstall(&plan(InstallMode::Uninstall).unwrap()).unwrap();
    assert!(commands.iter().all(|path| !f.target.join(path).exists()));
}

#[test]
fn editorial_bundle_is_complete_and_cannot_remove_owned_skills() {
    if !super::isolated::isolated_test(
        "bundles::editorial_bundle_is_complete_and_cannot_remove_owned_skills",
    ) {
        return;
    }
    let f = Fixture::new();
    let plan = |mode| {
        plan_install(
            &f.source,
            &f.target,
            PluginFormat::SkillsOnly,
            mode,
            None,
            false,
        )
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let marker = "install/writing-skill-files.txt";
    let asset_list = include_str!("../../../../install/writing-skill-files.txt");
    let original = [COLOR, SHEETS].join("\n");
    for name in [COLOR, SHEETS] {
        write_document(&f.source, name, b"native");
    }
    write(&f.source, LIST, original.as_bytes());
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
    let prior = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
    for name in asset_list.lines() {
        write(&f.source, name, &fs::read(root.join(name)).unwrap());
    }
    write(&f.source, marker, asset_list.as_bytes());
    let complete = [COLOR, SHEETS, marker]
        .into_iter()
        .chain(asset_list.lines())
        .collect::<Vec<_>>()
        .join("\n");
    for missing in [
        marker,
        "skills/persian/FULL-GUIDE.md",
        "skills/ux-writing/LICENSE",
    ] {
        let partial = complete
            .lines()
            .filter(|name| *name != missing)
            .collect::<Vec<_>>()
            .join("\n");
        write(&f.source, LIST, partial.as_bytes());
        assert!(plan(InstallMode::Update).is_err(), "{missing}");
        assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), prior);
    }
    write(&f.source, LIST, complete.as_bytes());
    let guide = "skills/persian/FULL-GUIDE.md";
    fs::remove_file(f.source.join(guide)).unwrap();
    assert!(plan(InstallMode::Update).is_err());
    assert_eq!(fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(), prior);
    write(&f.source, guide, &fs::read(root.join(guide)).unwrap());
    apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
    for name in asset_list.lines() {
        assert_eq!(
            fs::read(f.target.join(name)).unwrap(),
            fs::read(root.join(name)).unwrap()
        );
    }
    let installed = fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap();
    // The new signed-source descriptor must not be accepted as a historical
    // source when the editorial marker and every editorial asset disappear.
    write(
        &f.source,
        "plugin.json",
        &fs::read(root.join("plugin.json")).unwrap(),
    );
    write(&f.source, LIST, original.as_bytes());
    for name in asset_list.lines().chain(std::iter::once(marker)) {
        fs::remove_file(f.source.join(name)).unwrap();
    }
    assert!(plan(InstallMode::Update).is_err());
    assert_eq!(
        fs::read(f.target.join(OWNERSHIP_MANIFEST)).unwrap(),
        installed
    );
}
