use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::Value;
use tempfile::TempDir;

#[derive(Debug, PartialEq, Eq)]
enum EntryKind {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    kind: EntryKind,
    #[cfg(unix)]
    permissions: u32,
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Entry> {
    fn visit(root: &Path, path: &Path, entries: &mut BTreeMap<PathBuf, Entry>) {
        let metadata = fs::symlink_metadata(path).unwrap();
        let kind = if metadata.file_type().is_symlink() {
            EntryKind::Symlink(fs::read_link(path).unwrap())
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File(fs::read(path).unwrap())
        };
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o777
        };
        entries.insert(
            path.strip_prefix(root).unwrap().to_owned(),
            Entry {
                kind,
                #[cfg(unix)]
                permissions,
            },
        );
        if metadata.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                visit(root, &entry.unwrap().path(), entries);
            }
        }
    }
    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}

struct Fixture {
    temp: TempDir,
    source: PathBuf,
    target: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("install-parent/new-install");
        for directory in ["install", ".claude-plugin", "skills/numera"] {
            fs::create_dir_all(source.join(directory)).unwrap();
        }
        fs::write(
            source.join("install/skill-files.txt"),
            b".claude-plugin/plugin.json\nskills/numera/SKILL.md\n",
        )
        .unwrap();
        fs::write(
            source.join(".claude-plugin/plugin.json"),
            br#"{"name":"numera-comic-colorizer","version":"1.0.2"}"#,
        )
        .unwrap();
        fs::write(source.join("skills/numera/SKILL.md"), b"# Fixture skill\n").unwrap();
        fs::create_dir(target.parent().unwrap()).unwrap();
        fs::write(
            target.parent().unwrap().join("user-notes.md"),
            b"Preserve this unrelated file",
        )
        .unwrap();
        Self {
            temp,
            source,
            target,
        }
    }

    fn command(&self) -> Command {
        self.action("install")
    }

    fn action(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_numera-comic-colorizer"));
        command
            .current_dir(self.temp.path())
            .args(["--json", action, "--source"])
            .arg(&self.source)
            .arg("--target")
            .arg(&self.target)
            .args(["--format", "claude-code"])
            .env_remove("XDG_STATE_HOME")
            .env_remove("HOME")
            .env_remove("LOCALAPPDATA")
            .stdin(Stdio::null());
        command
    }

    fn assert_rejected_without_changes(&self, mut command: Command, expected: &str) {
        let before = snapshot(self.temp.path());
        let output = command.output().unwrap();
        assert_eq!(
            snapshot(self.temp.path()),
            before,
            "Rejected installer planning changed files, directories, links, or permissions"
        );
        assert!(!self.target.exists());
        assert!(
            !output.status.success(),
            "Installation unexpectedly succeeded: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(error["code"], "VALIDATION", "{error}");
        assert!(
            error["message"].as_str().unwrap().contains(expected),
            "Unexpected installer error: {error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn missing_user_state_directory_does_not_change_parent_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    fs::set_permissions(
        fixture.target.parent().unwrap(),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fixture
        .assert_rejected_without_changes(fixture.command(), "set an absolute user state directory");
}

#[test]
fn empty_and_relative_state_paths_are_not_used() {
    for value in ["", "relative-state-directory"] {
        let fixture = Fixture::new();
        let mut command = fixture.command();
        for name in ["XDG_STATE_HOME", "HOME", "LOCALAPPDATA"] {
            command.env(name, value);
        }
        fixture.assert_rejected_without_changes(command, "set an absolute user state directory");
    }
}

#[cfg(unix)]
#[test]
fn symlinked_state_directory_does_not_change_destination_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let fixture = Fixture::new();
    let unrelated = fixture.temp.path().join("unrelated");
    fs::create_dir(&unrelated).unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(unrelated.join("user-notes.md"), b"Preserve these notes").unwrap();
    let state = fixture.temp.path().join("state");
    fs::create_dir_all(state.join("numera-comic-colorizer")).unwrap();
    symlink(&unrelated, state.join("numera-comic-colorizer/locks")).unwrap();
    let mut command = fixture.command();
    command.env("XDG_STATE_HOME", state);
    fixture.assert_rejected_without_changes(command, "unsafe installer path:");
}

#[test]
fn reg_install_errors_profile_lock_uses_one_key_across_processes() {
    let fixture = Fixture::new();
    let profile = fixture
        .temp
        .path()
        .join("profile-directory".repeat(8))
        .join("state-directory".repeat(10));
    let locks = profile.join("numera-comic-colorizer/locks");
    assert!(locks.as_os_str().len() > 260);
    assert!(!locks.exists());
    let run = |action| {
        fixture
            .action(action)
            .env("LOCALAPPDATA", &profile)
            .env("XDG_STATE_HOME", &profile)
            .output()
            .unwrap()
    };
    let installed = run("install");
    assert!(installed.status.success(), "{installed:?}");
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
    let before = snapshot(&fixture.target);
    let rejected = run("update");
    assert!(!rejected.status.success());
    let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(error["code"], "VALIDATION");
    assert_eq!(error["installer_reason"], "busy");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("another installer is using this directory"),
        "{error}"
    );
    assert_eq!(before, snapshot(&fixture.target));
    drop(held);
    let updated = run("update");
    assert!(updated.status.success(), "{updated:?}");
    assert_eq!(fs::read_dir(locks).unwrap().count(), 1);
}

#[test]
fn reg_install_errors_conflict_and_invalid_input_are_distinguishable() {
    let fixture = Fixture::new();
    let profile = fixture.temp.path().join("profile");
    let command = |action| {
        let mut command = fixture.action(action);
        command
            .env("LOCALAPPDATA", &profile)
            .env("XDG_STATE_HOME", &profile);
        command
    };
    let invalid = command("update").output().unwrap();
    assert!(!invalid.status.success());
    let error: Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(error["code"], "VALIDATION");
    assert_eq!(error["installer_reason"], "invalid");
    let installed = command("install").output().unwrap();
    assert!(installed.status.success(), "{installed:?}");
    fs::write(fixture.target.join("skills/numera/SKILL.md"), b"edited").unwrap();
    let before = snapshot(&fixture.target);
    let rejected = command("update").output().unwrap();
    assert!(!rejected.status.success());
    let error: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(error["code"], "VALIDATION");
    assert_eq!(error["installer_reason"], "conflict");
    assert_eq!(before, snapshot(&fixture.target));
    let unrelated = Command::new(env!("CARGO_BIN_EXE_numera-comic-colorizer"))
        .current_dir(fixture.temp.path())
        .args(["--json", "storage-report", "--project", "nonexistent"])
        .output()
        .unwrap();
    assert!(!unrelated.status.success());
    let error: Value = serde_json::from_slice(&unrelated.stdout).unwrap();
    assert!(error.get("installer_reason").is_none());
}
