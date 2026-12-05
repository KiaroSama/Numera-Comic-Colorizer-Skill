use std::{fs, path::Path, process::Command};

#[test]
fn offline_installer_leaves_the_callers_state_directory_empty() {
    let profile = tempfile::tempdir().unwrap();
    let state_env = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "XDG_STATE_HOME"
    };
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "evaluate",
            "--offline",
            "--device",
            "cpu",
            "--workspace-root",
        ])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .env(state_env, profile.path())
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let installer = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "A35")
        .unwrap();
    assert_eq!(installer["status"], "pass", "{installer}");
    assert!(fs::read_dir(profile.path()).unwrap().next().is_none());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
