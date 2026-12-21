use super::*;

#[test]
fn reg_skill_headers_invalid_updates_preserve_installed_bundle() {
    if !isolated::isolated_test(
        "skill_headers::reg_skill_headers_invalid_updates_preserve_installed_bundle",
    ) {
        return;
    }
    let fixture = Fixture::new();
    let plan = |mode| {
        plan_install(
            &fixture.source,
            &fixture.target,
            PluginFormat::SkillsOnly,
            mode,
            None,
            false,
        )
    };
    let guide = "skills/numera-comic-colorizer/references/guide.md";
    write(
        &fixture.source,
        "install/skill-files.txt",
        [COLOR, SHEETS, guide].join("\n").as_bytes(),
    );
    write_document(&fixture.source, COLOR, b"[Read](references/guide.md)");
    write_document(&fixture.source, SHEETS, b"Sheet instructions");
    write(
        &fixture.source,
        guide,
        b"A linked guide can be ordinary Markdown.",
    );
    apply_install(&plan(InstallMode::Install).unwrap()).unwrap();
    let before = [COLOR, SHEETS, guide, OWNERSHIP_MANIFEST]
        .map(|file| fs::read(fixture.target.join(file)).unwrap());
    let malformed: &[&[u8]] = &[
        b"---\nname: numera-comic-colorizer\ndescription: Fixture\n---\n  ",
        b"---\nname: numera-comic-colorizer-character-sheets\ndescription: Fixture\n---\nBody",
        b"---\nname: numera-comic-colorizer\n---\nBody",
        b"\xff",
    ];
    for bytes in malformed {
        write(&fixture.source, COLOR, bytes);
        assert!(plan(InstallMode::Update).is_err());
        assert_eq!(
            [COLOR, SHEETS, guide, OWNERSHIP_MANIFEST]
                .map(|file| fs::read(fixture.target.join(file)).unwrap()),
            before
        );
    }
    write(
        &fixture.source,
        COLOR,
        b"---\r\nname: numera-comic-colorizer\r\ndescription: Fixture\r\n---\r\nUpdated",
    );
    apply_update(&plan(InstallMode::Update).unwrap()).unwrap();
}
