use super::*;

#[test]
fn reg_unix_mode_portable_install_checks_executable_permissions() {
    if !isolated::isolated_test(
        "unix_mode::reg_unix_mode_portable_install_checks_executable_permissions",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let binary = if cfg!(windows) {
        "bin/numera-comic-colorizer.exe"
    } else {
        "bin/numera-comic-colorizer"
    };
    let source = fixture.source.join(binary);
    let target = fixture.target.join(binary);
    let plan = |mode| {
        plan_install(
            &fixture.source,
            &fixture.target,
            PluginFormat::PortableBinary,
            mode,
            None,
            false,
        )
    };
    write(&fixture.source, binary, b"harmless fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(plan(InstallMode::Install).is_err());
        fs::set_permissions(&source, fs::Permissions::from_mode(0o744)).unwrap();
        let pending = plan(InstallMode::Install).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(apply_install(&pending).is_err());
        assert!(!target.exists());
        fs::set_permissions(&source, fs::Permissions::from_mode(0o744)).unwrap();
    }
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
    let peer = fixture.target.join("peer");
    fs::hard_link(&target, &peer).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o744
        );
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(plan(InstallMode::Update).is_err());
        assert_eq!(
            fs::metadata(&peer).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(plan(InstallMode::Update).is_err());
    }
    #[cfg(windows)]
    {
        assert_eq!(fs::read(&source).unwrap(), b"harmless fixture");
        apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
    }
    assert_eq!(fs::read(&peer).unwrap(), b"harmless fixture");
    assert_eq!(fs::read(&target).unwrap(), b"harmless fixture");
}
