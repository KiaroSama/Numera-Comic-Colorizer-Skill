use std::fs;
use std::path::{Path, PathBuf};

use colorizer_install::{
    InstallError, InstallMode, InstallPlan, OWNERSHIP_MANIFEST, PluginFormat, apply_install,
    apply_uninstall, apply_update, default_install_path, plan_install,
};
use tempfile::TempDir;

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
        write(&fixture.source, name, name.as_bytes());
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
