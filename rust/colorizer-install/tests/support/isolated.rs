use std::{env, process::Command};

const GUARD: &str = "NUMERA_INSTALL_TEST_CHILD";

// Returns true in the selected child, false after the verified child has finished.
pub(crate) fn isolated_test(name: &str) -> bool {
    if let Some(child) = env::var_os(GUARD) {
        assert_eq!(child, name);
        return true;
    }

    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(GUARD, name)
        .env("LOCALAPPDATA", &profile)
        .env("XDG_STATE_HOME", &profile)
        .env("HOME", &profile)
        .env("TMP", root.path())
        .env("TEMP", root.path())
        .env("TMPDIR", root.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("running 1 test")
            && stdout.contains("1 passed; 0 failed; 0 ignored"),
        "{name}: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}
