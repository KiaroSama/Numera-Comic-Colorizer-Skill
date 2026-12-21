use super::*;
use colorizer_install::{plan_uninstall, preview_install};

#[test]
fn reg_uninstall_policy_generic_and_preview_require_owned_targets() {
    if !isolated::isolated_test(
        "uninstall_policy::reg_uninstall_policy_generic_and_preview_require_owned_targets",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let preview = |format, overwrite| {
        preview_install(
            &fixture.source,
            &fixture.target,
            format,
            InstallMode::Uninstall,
            overwrite,
        )
    };
    let generic = |format, overwrite| {
        plan_install(
            &fixture.source,
            &fixture.target,
            format,
            InstallMode::Uninstall,
            None,
            overwrite,
        )
    };
    assert!(preview(None, false).is_err());
    assert!(plan_uninstall(&fixture.target).is_err());
    assert!(generic(PluginFormat::ClaudeCode, false).is_err());
    write(&fixture.source, "owned.md", b"original");
    apply_install(
        &fixture
            .plan(InstallMode::Install, &["owned.md"], false)
            .unwrap(),
    )
    .unwrap();
    assert!(generic(PluginFormat::Codex, false).is_err());
    assert!(preview(Some(PluginFormat::Codex), false).is_err());
    assert!(generic(PluginFormat::ClaudeCode, true).is_err());
    assert!(preview(None, true).is_err());
    write(&fixture.target, "owned.md", b"local edit");
    for overwrite in [false, true] {
        assert!(generic(PluginFormat::ClaudeCode, overwrite).is_err());
        assert!(preview(None, overwrite).is_err());
    }
    assert!(plan_uninstall(&fixture.target).is_err());
    assert_eq!(
        fs::read(fixture.target.join("owned.md")).unwrap(),
        b"local edit"
    );
    write(&fixture.source, "owned.md", b"updated");
    apply_update(
        &fixture
            .plan(InstallMode::Update, &["owned.md"], true)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(preview(None, false).unwrap().remove, ["owned.md"]);
    assert!(plan_uninstall(&fixture.target).is_ok());
    assert_eq!(
        apply_uninstall(&generic(PluginFormat::ClaudeCode, false).unwrap())
            .unwrap()
            .removed,
        ["owned.md"]
    );
}
