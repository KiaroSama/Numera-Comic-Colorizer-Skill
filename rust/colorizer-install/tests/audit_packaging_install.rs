#[path = "support/isolated.rs"]
mod isolated;

use std::fs;
use std::path::Path;

use colorizer_install::{
    InstallError, InstallMode, OWNERSHIP_MANIFEST, PluginFormat, apply_install, plan_install,
};

const MANIFEST: &str = ".claude-plugin/plugin.json";

fn stage_bundle(root: &Path) {
    fs::create_dir_all(root.join(".claude-plugin")).unwrap();
    fs::create_dir_all(root.join("install")).unwrap();
    fs::write(
        root.join(MANIFEST),
        b"{\"name\":\"numera-comic-colorizer\"}",
    )
    .unwrap();
    fs::write(
        root.join("install/skill-files.txt"),
        format!("{MANIFEST}\n"),
    )
    .unwrap();
}

#[test]
fn readme_bundle_and_plugin_roots_install_with_spaces_and_unicode() {
    if !isolated::isolated_test("readme_bundle_and_plugin_roots_install_with_spaces_and_unicode") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let local_app_data = temp.path().join("Local App Data 漫画");
    let bundle = local_app_data.join("Numera Comic Colorizer Bundle");
    let plugin = local_app_data.join("Numera Comic Colorizer Plugins/Claude");
    stage_bundle(&bundle);

    let plan = plan_install(
        &bundle,
        &plugin,
        PluginFormat::ClaudeCode,
        InstallMode::Install,
        None,
        false,
    )
    .unwrap();
    apply_install(&plan).unwrap();

    assert_eq!(
        fs::read(plugin.join(MANIFEST)).unwrap(),
        fs::read(bundle.join(MANIFEST)).unwrap()
    );
    assert!(plugin.join(OWNERSHIP_MANIFEST).is_file());
}

#[test]
fn installer_still_rejects_a_target_inside_the_bundle() {
    if !isolated::isolated_test("installer_still_rejects_a_target_inside_the_bundle") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let bundle = temp.path().join("Numera Comic Colorizer Bundle");
    let plugin = bundle.join("Claude Plugin");
    stage_bundle(&bundle);

    let plan = plan_install(
        &bundle,
        &plugin,
        PluginFormat::ClaudeCode,
        InstallMode::Install,
        None,
        false,
    );
    assert!(matches!(
        plan,
        Err(InstallError::Invalid(
            "source and installation roots may not overlap"
        ))
    ));
    assert!(!plugin.exists());
}
