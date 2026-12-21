use super::*;
use colorizer_install::{plan_uninstall, preview_install};

#[test]
fn reg_missing_owned_uninstall_skips_only_verified_absences() {
    if !isolated::isolated_test(
        "missing_owned::reg_missing_owned_uninstall_skips_only_verified_absences",
    ) {
        return;
    }
    let fixture = Fixture::new();
    write(&fixture.source, "first.md", b"first");
    write(&fixture.source, "second.md", b"second");
    apply_install(
        &fixture
            .plan(InstallMode::Install, &["first.md", "second.md"], false)
            .unwrap(),
    )
    .unwrap();
    let first = fixture.target.join("first.md");
    let second = fixture.target.join("second.md");
    write(&fixture.target, "personal.md", b"keep");
    fs::remove_file(&first).unwrap();
    assert!(
        fixture
            .plan(InstallMode::Update, &["first.md", "second.md"], false)
            .is_err()
    );
    fs::remove_dir_all(&fixture.source).unwrap();
    let preview = || {
        preview_install(
            &fixture.source,
            &fixture.target,
            None,
            InstallMode::Uninstall,
            false,
        )
    };
    assert_eq!(preview().unwrap().remove, ["second.md"]);
    let pending = plan_uninstall(&fixture.target).unwrap();
    // Even identical contents may have been recreated independently after planning.
    fs::write(&first, b"first").unwrap();
    assert!(matches!(
        apply_uninstall(&pending),
        Err(InstallError::Changed(_))
    ));
    assert_eq!(fs::read(&first).unwrap(), b"first");
    fs::remove_file(&first).unwrap();
    fs::create_dir(&first).unwrap();
    assert!(preview().is_err());
    assert!(plan_uninstall(&fixture.target).is_err());
    fs::remove_dir(&first).unwrap();
    fs::write(&second, b"edited").unwrap();
    assert!(preview().is_err());
    assert!(plan_uninstall(&fixture.target).is_err());
    fs::write(&second, b"second").unwrap();
    assert_eq!(
        apply_uninstall(&plan_uninstall(&fixture.target).unwrap())
            .unwrap()
            .removed,
        ["second.md"]
    );
    assert!(!first.exists() && !second.exists());
    assert!(!fixture.target.join(OWNERSHIP_MANIFEST).exists());
    assert_eq!(
        fs::read(fixture.target.join("personal.md")).unwrap(),
        b"keep"
    );
    assert!(plan_uninstall(&fixture.target).is_err());
}
