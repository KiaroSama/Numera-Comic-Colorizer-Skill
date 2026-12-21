use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use tempfile::TempDir;

// An integration-test executable can opt into the extracted release CLI before its first call.
pub static CLI: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

// A Windows fixture can take more than 20 seconds to start.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) { 90 } else { 20 });

pub fn run<const N: usize>(cwd: &Path, args: [&str; N]) -> Output {
    run_with_timeout(cwd, args, COMMAND_TIMEOUT)
}

pub fn run_with_timeout<const N: usize>(cwd: &Path, args: [&str; N], timeout: Duration) -> Output {
    let stdout = tempfile::NamedTempFile::new_in(cwd).unwrap();
    let stderr = tempfile::NamedTempFile::new_in(cwd).unwrap();
    let mut command = Command::new(
        CLI.get_or_init(|| PathBuf::from(env!("CARGO_BIN_EXE_numera-comic-colorizer"))),
    );
    command
        .current_dir(cwd)
        .arg("--json")
        .args(args.map(OsStr::new))
        .stdin(Stdio::null())
        .stdout(File::options().write(true).open(stdout.path()).unwrap())
        .stderr(File::options().write(true).open(stderr.path()).unwrap());
    let _profile = if matches!(args.first(), Some(&"install" | &"update" | &"uninstall")) {
        let profile = tempfile::tempdir_in(cwd).unwrap();
        command
            .env("LOCALAPPDATA", profile.path())
            .env("XDG_STATE_HOME", profile.path())
            .env("HOME", profile.path());
        Some(profile)
    } else {
        None
    };
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("CLI did not finish within {timeout:?} for {args:?}: {result:?}");
            }
        }
    };
    Output {
        status,
        stdout: fs::read(stdout.path()).unwrap(),
        stderr: fs::read(stderr.path()).unwrap(),
    }
}

pub fn ok<const N: usize>(cwd: &Path, args: [&str; N]) -> Value {
    let output = run(cwd, args);
    assert!(
        output.status.success(),
        "{args:?}: {}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{args:?}: {error}: {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

pub fn read<T: serde::de::DeserializeOwned>(path: impl AsRef<Path>) -> T {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

pub fn chapter() -> io::Result<(TempDir, PathBuf)> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("Chapter 01 日本語 فارسی");
    fs::create_dir(&input)?;
    Ok((temp, input))
}
