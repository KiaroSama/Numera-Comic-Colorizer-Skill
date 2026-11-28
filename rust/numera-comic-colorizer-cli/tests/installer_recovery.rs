use std::{fs, process::Command};

use colorizer_install::{
    InstallMode, OWNERSHIP_MANIFEST, OWNERSHIP_MARKER, PluginFormat, apply_install, plan_install,
};
use colorizer_ir::Sha256Digest;
use serde_json::json;

#[test]
fn uninstall_recovers_an_interrupted_update_without_its_source_bundle() {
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
