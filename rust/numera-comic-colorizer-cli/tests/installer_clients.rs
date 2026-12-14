mod support;

use colorizer_install::OWNERSHIP_MANIFEST;
use std::{fs, path::Path};
use support::{ok, run};

fn source() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

const SKILL: &str = "numera-comic-colorizer/SKILL.md";
const SHEETS: &str = "numera-comic-colorizer-character-sheets/SKILL.md";
const GUIDE: &str = "numera-comic-colorizer/references/quality-review.md";

#[test]
fn project_clients_keep_references_in_the_chosen_skills_directory() {
    let (temp, project) = support::chapter().unwrap();
    let dir = temp.path();
    let source = source();
    let name = project.file_name().unwrap().to_str().unwrap();
    for (client, rel) in [
        ("claude", ".claude/skills"),
        ("codex", ".agents/skills"),
        ("cursor", ".cursor/skills"),
        ("kiro", ".kiro/skills"),
        ("cline", ".cline/skills"),
        ("hermes", ".hermes/skills"),
        ("opencode", ".opencode/skills"),
        ("antigravity", ".agents/skills"),
        ("copilot", ".github/skills"),
        ("vscode", ".github/skills"),
        ("pi", ".agents/skills"),
        ("gemini", ".agents/skills"),
        ("openclaw", "skills"),
        ("qwen", ".qwen/skills"),
        ("grok-build", ".grok/skills"),
    ] {
        let target = dir.join(name).join(rel);
        let command = |action| {
            ok(
                dir,
                [
                    action,
                    "--source",
                    &source,
                    "--client",
                    client,
                    "--project",
                    name,
                ],
            )
        };
        command("install");
        for asset in [SKILL, SHEETS, GUIDE] {
            assert_eq!(
                fs::read(target.join(asset)).unwrap(),
                fs::read(Path::new(&source).join("skills").join(asset)).unwrap(),
                "{client}"
            );
        }
        assert!(!target.join("skills").exists());
        assert!(!target.join("plugin.json").exists());
        let marker: serde_json::Value = support::read(target.join(OWNERSHIP_MANIFEST));
        assert!(
            marker["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["relpath"] == GUIDE)
        );
        fs::write(target.join("personal.txt"), b"mine").unwrap();
        command("update");
        ok(dir, ["uninstall", "--project", name, "--client", client]);
        assert_eq!(fs::read(target.join("personal.txt")).unwrap(), b"mine");
        assert!(!target.join(SKILL).exists() && !target.join(OWNERSHIP_MANIFEST).exists());
    }
}

#[test]
fn preview_shows_relative_changes_and_never_recovers_an_interrupted_target() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = source();
    let target = "Chosen custom directory";
    let root = dir.join(target);
    let preview = |action| {
        ok(
            dir,
            [
                action,
                "--source",
                &source,
                "--skills-dir",
                target,
                "--preview",
            ],
        )
    };
    let first = preview("install");
    assert!(
        first["write"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == GUIDE)
    );
    assert!(!first.to_string().contains(&*dir.to_string_lossy()));
    assert!(!root.exists());
    ok(
        dir,
        ["install", "--source", &source, "--skills-dir", target],
    );
    let before = fs::read(root.join(OWNERSHIP_MANIFEST)).unwrap();
    assert!(preview("update")["write"].as_array().unwrap().is_empty());
    let removal = ok(dir, ["uninstall", "--skills-dir", target, "--preview"]);
    assert_eq!(first["write"], removal["remove"]);
    assert_eq!(fs::read(root.join(OWNERSHIP_MANIFEST)).unwrap(), before);
    let pending = root.join(".numera-comic-colorizer-transaction");
    fs::create_dir(&pending).unwrap();
    assert!(
        !run(dir, ["uninstall", "--skills-dir", target, "--preview"])
            .status
            .success()
    );
    assert!(pending.exists());
    fs::remove_dir(&pending).unwrap();
    fs::write(root.join(SKILL), b"user change").unwrap();
    assert!(
        !run(dir, ["update", "--source", &source, "--skills-dir", target])
            .status
            .success()
    );
    assert!(
        !run(dir, ["uninstall", "--skills-dir", target])
            .status
            .success()
    );
    assert_eq!(fs::read(root.join(SKILL)).unwrap(), b"user change");
    fs::copy(
        Path::new(&source).join("skills").join(SKILL),
        root.join(SKILL),
    )
    .unwrap();
    ok(dir, ["update", "--source", &source, "--skills-dir", target]);
    ok(dir, ["uninstall", "--skills-dir", target]);
    assert!(!root.join(SHEETS).exists());
}

#[test]
fn incomplete_and_mixed_destinations_fail_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let src = source();
    let rejects = [
        run(dir, ["install", "--source", &src]),
        run(dir, ["install", "--source", &src, "--project", "here"]),
        run(dir, ["install", "--source", &src, "--client", "codex"]),
        run(dir, ["install", "--source", &src, "--target", "here"]),
        run(
            dir,
            [
                "install",
                "--source",
                &src,
                "--skills-dir",
                "here",
                "--format",
                "codex",
            ],
        ),
        run(
            dir,
            [
                "install",
                "--source",
                &src,
                "--skills-dir",
                "here",
                "--target",
                "here",
                "--format",
                "codex",
            ],
        ),
        run(
            dir,
            [
                "install",
                "--source",
                &src,
                "--project",
                "here",
                "--client",
                "pi",
                "--skills-dir",
                "here",
            ],
        ),
        run(
            dir,
            [
                "install", "--source", &src, "--client", "pi", "--target", "here", "--format", "pi",
            ],
        ),
    ];
    assert!(rejects.iter().all(|out| !out.status.success()));
    assert!(!dir.join("here").exists());
    ok(
        dir,
        [
            "install", "--source", &src, "--format", "kiro", "--target", "here",
        ],
    );
    assert!(
        !run(dir, ["uninstall", "--skills-dir", "here"])
            .status
            .success()
    );
    assert!(dir.join("here/dev.kiro/INSTRUCTIONS.md").is_file());
    ok(dir, ["uninstall", "--target", "here"]);
}

#[test]
fn aliases_share_only_compatible_formats() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let src = source();
    for (client, canonical, entry) in [
        ("cline", "agent-bundle", "plugin.json"),
        ("grok-build", "agent-bundle", "plugin.json"),
        ("mistral-vibe", "agent-bundle", "plugin.json"),
        ("nanobot", "agent-bundle", "plugin.json"),
        ("openclaw", "agent-bundle", "plugin.json"),
        (
            "factory-droid",
            "claude-code",
            ".claude-plugin/marketplace.json",
        ),
        ("qwen-code", "qwen", "qwen-extension.json"),
    ] {
        let root = dir.join("host");
        let preview = ok(
            dir,
            [
                "install",
                "--source",
                &src,
                "--format",
                client,
                "--target",
                "host",
                "--preview",
            ],
        );
        let writes = preview["write"].as_array().unwrap();
        assert!(writes.iter().any(|path| path == entry), "{client}");
        assert!(!root.join(entry).exists());
        assert!(!root.join(OWNERSHIP_MANIFEST).exists());
        ok(
            dir,
            [
                "install", "--source", &src, "--format", client, "--target", "host",
            ],
        );
        assert!(root.join(entry).is_file());
        for item in [SKILL, SHEETS, GUIDE] {
            let path = Path::new("skills").join(item);
            assert_eq!(
                fs::read(root.join(&path)).unwrap(),
                fs::read(Path::new(&src).join(path)).unwrap(),
                "{client}"
            );
        }
        if canonical == "agent-bundle" {
            assert_eq!(preview["format"], "agent_bundle");
            assert!(!root.join("commands").exists());
        }
        ok(
            dir,
            [
                "update", "--source", &src, "--format", canonical, "--target", "host",
            ],
        );
        ok(dir, ["uninstall", "--target", "host"]);
        assert!(!root.join(entry).exists());
        assert!(!root.join("skills").join(SHEETS).exists());
    }
}

#[cfg(unix)]
#[test]
fn linked_project_directory_is_not_an_installation_destination() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join(".agents")).unwrap();
    let result = run(
        dir.path(),
        [
            "install",
            "--source",
            &source(),
            "--project",
            ".",
            "--client",
            "codex",
        ],
    );
    assert!(!result.status.success());
    assert!(!outside.path().join("skills").exists());
}
