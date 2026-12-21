use super::*;

#[test]
fn reg_lock_fixtures_install_contention_update_and_uninstall() {
    if !isolated::isolated_test(
        "lock_fixtures::reg_lock_fixtures_install_contention_update_and_uninstall",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert_eq!(std::env::var_os("XDG_STATE_HOME").unwrap(), profile);
    let sentinel = profile.with_file_name("sentinel-profile");
    let sentinel_locks = sentinel.join("numera-comic-colorizer/locks");
    fs::create_dir_all(&sentinel_locks).unwrap();
    fs::write(sentinel_locks.join("sentinel"), b"keep").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sentinel_locks, fs::Permissions::from_mode(0o755)).unwrap();
    }
    write(&fixture.source, "skill.md", b"initial");
    apply_install(
        &fixture
            .plan(InstallMode::Install, &["skill.md"], false)
            .unwrap(),
    )
    .unwrap();
    let locks = profile.join("numera-comic-colorizer/locks");
    let path = fs::read_dir(&locks)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    held.try_lock().unwrap();
    assert!(matches!(
        fixture.plan(InstallMode::Update, &["skill.md"], false),
        Err(InstallError::Busy)
    ));
    drop(held);
    write(&fixture.source, "skill.md", b"updated");
    apply_update(
        &fixture
            .plan(InstallMode::Update, &["skill.md"], false)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        fs::read(fixture.target.join("skill.md")).unwrap(),
        b"updated"
    );
    apply_uninstall(&fixture.plan(InstallMode::Uninstall, &[], false).unwrap()).unwrap();
    assert!(!fixture.target.join("skill.md").exists());
    assert_eq!(fs::read_dir(locks).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&sentinel_locks).unwrap().count(), 1);
    assert_eq!(fs::read(sentinel_locks.join("sentinel")).unwrap(), b"keep");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(sentinel_locks).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}
