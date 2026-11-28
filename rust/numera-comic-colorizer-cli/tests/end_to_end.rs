#[path = "support/flow.rs"]
mod flow;
mod support;

use std::{fs, path::Path};

use colorizer_ir::{MaskSet, Project};
use flow::Flow;
use serde_json::Value;
use support::{ok, read, run};

#[test]
fn offline_chapter_reopens_with_exact_pixels_and_protects_source_art() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    assert_eq!(f.compose()[0]["protected_changed_pixels"], 0);
    let source_page = f.project().pages.remove(0);
    let id = &source_page.page_id;
    let masks: MaskSet = read(f.work.join(format!("masks/{id}.json")));
    let plane = |relative: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(relative.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let (p, e, u) = (
        plane(&masks.p_relpath),
        plane(&masks.e_relpath),
        plane(&masks.u_relpath),
    );
    let pixels = |path: &Path| image::open(path).unwrap().into_rgba8();
    let original = pixels(&f.work.join(source_page.canonical_relpath.as_str()));
    let rendered = pixels(&f.work.join(format!("rendered/{id}.png")));
    let mut protected = 0;
    let mut changed = 0;
    for (i, (a, b)) in original.pixels().zip(rendered.pixels()).enumerate() {
        if p[i] != 0 || u[i] != 0 || e[i] == 0 {
            protected += 1;
            assert_eq!(a, b, "protected sample at pixel {i}");
        } else if a != b {
            changed += 1;
        }
    }
    assert!(
        protected > 0 && changed > 0,
        "fixture must exercise protection and color change"
    );
    f.review();
    assert_eq!(
        f.ok([
            "export",
            "--project",
            f.project_arg(),
            "--out",
            "Final chapter.cbz"
        ])["page_count"],
        2
    );
    assert_eq!(
        f.ok([
            "qa",
            "package",
            "--project",
            f.project_arg(),
            "--package",
            "Final chapter.cbz"
        ])["page_count"],
        2
    );
    f.ok(["import", "Final chapter.cbz", "--out", "Reopened"]);
    let reopened_base = f.temp.path().join("Reopened/work");
    let reopened: Project = read(reopened_base.join("project.json"));
    assert_eq!(reopened.pages.len(), 2);
    assert_eq!(
        pixels(&reopened_base.join(reopened.pages[0].canonical_relpath.as_str())),
        rendered
    );
    let cover = f.project().pages.remove(1);
    assert_eq!(
        pixels(&reopened_base.join(reopened.pages[1].canonical_relpath.as_str())),
        pixels(&f.work.join(cover.canonical_relpath.as_str()))
    );

    let canary = "fixture-secret-canary";
    flow::write(
        f.temp.path().join("invalid-policy.json"),
        &serde_json::json!({ canary: true }),
    );
    let bad = run(
        f.temp.path(),
        [
            "qa",
            "check",
            "--project",
            f.project_arg(),
            "--policy",
            "invalid-policy.json",
        ],
    );
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stdout).contains(canary));
    let log = fs::read_to_string(f.work.join("logs/run.jsonl")).unwrap();
    let readable = fs::read_to_string(f.work.join("logs/run.log")).unwrap();
    assert!(!log.contains(canary) && !readable.contains(canary));
    let events = log
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert!(events.iter().any(|entry| entry["level"] == "INFO"));
    assert!(events.iter().any(|entry| entry["level"] == "ERROR"));
    for entry in events {
        time::PrimitiveDateTime::parse(
            entry["utc"].as_str().unwrap(),
            time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC"),
        )
        .unwrap();
        assert_eq!(entry["component"], "cli");
    }
}

#[test]
fn portable_cli_install_update_and_uninstall_leave_revayat_intact() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Package 日本語");
    let dst = dir.path().join("Installed فارسی");
    fs::create_dir_all(src.join("install")).unwrap();
    fs::create_dir_all(src.join("skills/numera")).unwrap();
    fs::create_dir_all(dst.join("skills/revayat")).unwrap();
    let peer = dst.join("skills/revayat/SKILL.md");
    let own = dst.join("skills/numera/SKILL.md");
    let peer_manifest = dst.join(".revayat-comic-install.json");
    fs::write(&peer, b"unrelated Revayat skill").unwrap();
    fs::write(&peer_manifest, b"{\"owner\":\"revayat-comic\"}").unwrap();
    fs::write(
        src.join("install/skill-files.txt"),
        "plugin.json\nskills/numera/SKILL.md\n",
    )
    .unwrap();
    fs::write(src.join("plugin.json"), b"{\"name\":\"fixture\"}").unwrap();
    fs::write(src.join("skills/numera/SKILL.md"), b"v1").unwrap();
    let assert_revayat = || {
        assert_eq!(fs::read(&peer).unwrap(), b"unrelated Revayat skill");
        assert_eq!(
            fs::read(&peer_manifest).unwrap(),
            b"{\"owner\":\"revayat-comic\"}"
        );
    };
    for (action, bytes) in [("install", b"v1"), ("update", b"v2")] {
        fs::write(src.join("skills/numera/SKILL.md"), bytes).unwrap();
        let result = ok(
            dir.path(),
            [
                action,
                "--source",
                src.to_str().unwrap(),
                "--target",
                dst.to_str().unwrap(),
                "--format",
                "agent-plugins",
            ],
        );
        assert_eq!(result["mode"], action);
        assert_eq!(fs::read(&own).unwrap(), bytes);
        assert_revayat();
    }
    let result = ok(dir.path(), ["uninstall", "--target", dst.to_str().unwrap()]);
    assert_eq!(result["mode"], "uninstall");
    assert!(!own.exists());
    assert!(!dst.join("plugin.json").exists());
    assert!(!dst.join(colorizer_install::OWNERSHIP_MANIFEST).exists());
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 2);
    assert_revayat();
}
