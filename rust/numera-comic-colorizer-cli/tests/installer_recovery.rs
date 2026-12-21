#[path = "../../colorizer-install/tests/support/isolated.rs"]
mod isolated;
mod support;

use std::{fs, process::Command};

use colorizer_install::{
    InstallMode, OWNERSHIP_MANIFEST, OWNERSHIP_MARKER, PluginFormat, apply_install, plan_install,
};
use colorizer_ir::Sha256Digest;
use serde_json::json;

#[test]
fn retry_rolls_back_then_installs_the_updated_file() -> Result<(), Box<dyn std::error::Error>> {
    const SKILL: &str = "skills/numera-comic-colorizer/SKILL.md";
    const SHEET: &str = "skills/numera-comic-colorizer-character-sheets/SKILL.md";
    const OLD_SKILL: &[u8] =
        b"---\nname: numera-comic-colorizer\ndescription: Fixture\n---\nold skill";
    const NEW_SKILL: &[u8] =
        b"---\nname: numera-comic-colorizer\ndescription: Fixture\n---\nnew skill";
    const SHEET_DOC: &[u8] =
        b"---\nname: numera-comic-colorizer-character-sheets\ndescription: Fixture\n---\nsheet";
    let (temp, source) = support::chapter()?;
    let dir = temp.path();
    let src = source.file_name().unwrap().to_str().unwrap();
    for file in [SKILL, SHEET, "install/skill-files.txt"] {
        fs::create_dir_all(source.join(file).parent().unwrap())?;
    }
    fs::write(
        source.join("install/skill-files.txt"),
        format!("{SKILL}\n{SHEET}\n"),
    )?;
    fs::write(source.join(SKILL), OLD_SKILL)?;
    fs::write(source.join(SHEET), SHEET_DOC)?;
    let args = |op, target| {
        [
            op,
            "--source",
            src,
            "--target",
            target,
            "--format",
            "skills-only",
        ]
    };
    support::ok(dir, args("install", "installed"));
    fs::write(source.join(SKILL), NEW_SKILL)?;
    support::ok(dir, args("install", "clean"));

    let root = dir.join("installed");
    let target = root.join(SKILL);
    let tx = root.join(".numera-comic-colorizer-transaction");
    fs::create_dir(&tx)?;
    let old = fs::read(root.join(OWNERSHIP_MANIFEST))?;
    let new = fs::read(dir.join("clean").join(OWNERSHIP_MANIFEST))?;
    let journal = json!({
        "ownership": OWNERSHIP_MARKER, "linked_staging": true,
        "swaps": [
            {"relpath": SKILL, "before": Sha256Digest::from_bytes(OLD_SKILL),
             "after": Sha256Digest::from_bytes(NEW_SKILL)},
            {"relpath": OWNERSHIP_MANIFEST, "before": Sha256Digest::from_bytes(&old),
             "after": Sha256Digest::from_bytes(&new)}
        ],
        "create_dirs": [], "retire_dirs": []
    });
    fs::write(tx.join("pending.json"), serde_json::to_vec(&journal)?)?;
    fs::rename(&target, tx.join("b0"))?;
    fs::write(tx.join("s0"), NEW_SKILL)?;
    fs::hard_link(tx.join("s0"), &target)?;
    fs::write(&target, b"personal edit")?;

    let retry = args("update", "installed");
    let rejected = support::run(dir, retry);
    assert!(!rejected.status.success());
    let error: serde_json::Value = serde_json::from_slice(&rejected.stdout)?;
    assert_eq!(error["installer_reason"], "changed");
    assert_eq!(fs::read(tx.join("b0"))?, OLD_SKILL);
    let saved = dir.join("saved.md");
    fs::rename(&target, &saved)?;
    for _ in 0..2 {
        support::ok(dir, retry);
        assert_eq!(fs::read(&target)?, NEW_SKILL);
        assert_eq!(fs::read(&saved)?, b"personal edit");
        assert!(!tx.exists());
        let actual: serde_json::Value = support::read(root.join(OWNERSHIP_MANIFEST));
        assert_eq!(actual, serde_json::from_slice::<serde_json::Value>(&new)?);
    }
    Ok(())
}

#[test]
fn uninstall_recovers_an_interrupted_update_without_its_source_bundle() {
    if !isolated::isolated_test(
        "uninstall_recovers_an_interrupted_update_without_its_source_bundle",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let target = temp.path().join("installation");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("skill.md"), b"old skill").unwrap();
    apply_install(
        &plan_install(
            &source,
            &target,
            PluginFormat::ClaudeCode,
            InstallMode::Install,
            Some(&["skill.md".to_owned()]),
            false,
        )
        .unwrap(),
    )
    .unwrap();
    let old_manifest = fs::read(target.join(OWNERSHIP_MANIFEST)).unwrap();
    let mut new_manifest: serde_json::Value = serde_json::from_slice(&old_manifest).unwrap();
    new_manifest["files"][0]["sha256"] = json!(Sha256Digest::from_bytes(b"new skill"));
    let new_manifest = serde_json::to_vec_pretty(&new_manifest).unwrap();
    let transaction = target.join(".numera-comic-colorizer-transaction");
    fs::create_dir(&transaction).unwrap();
    fs::rename(target.join("skill.md"), transaction.join("b0")).unwrap();
    fs::write(target.join("skill.md"), b"new skill").unwrap();
    fs::rename(target.join(OWNERSHIP_MANIFEST), transaction.join("b1")).unwrap();
    fs::write(transaction.join("s1"), &new_manifest).unwrap();
    let journal = json!({
        "ownership":OWNERSHIP_MARKER,
        "swaps":[
            {"relpath":"skill.md","before":Sha256Digest::from_bytes(b"old skill"),
             "after":Sha256Digest::from_bytes(b"new skill")},
            {"relpath":OWNERSHIP_MANIFEST,"before":Sha256Digest::from_bytes(&old_manifest),
             "after":Sha256Digest::from_bytes(&new_manifest)}
        ],
        "create_dirs":[], "retire_dirs":[]
    });
    fs::write(
        transaction.join("pending.json"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    fs::write(target.join("user-notes.md"), b"keep me").unwrap();
    fs::remove_dir_all(source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_numera-comic-colorizer"))
        .arg("uninstall")
        .arg("--target")
        .arg(&target)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "uninstall did not recover: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!target.join("skill.md").exists());
    assert!(!target.join(OWNERSHIP_MANIFEST).exists());
    assert!(!transaction.exists());
    assert_eq!(fs::read(target.join("user-notes.md")).unwrap(), b"keep me");
}
