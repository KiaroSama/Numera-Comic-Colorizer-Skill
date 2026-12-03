#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use colorizer_ir::Sha256Digest;
use flow::{Flow, write};
use serde_json::{Value, json};

fn audit_log(level: &str, message: impl std::fmt::Display) {
    assert!(["INFO", "WARNING", "ERROR", "DEBUG"].contains(&level));
    eprintln!(
        "{} [{level}] [cast-scope-audit] {message}",
        time::OffsetDateTime::now_utc()
    );
}

fn register(f: &Flow, state: &str) {
    write(
        f.temp.path().join("roster.json"),
        &json!({
            "schema_version":1,
            "appearances":[{"character_id":"character-1", "state_id":state}]
        }),
    );
    f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "roster.json",
    ]);
    image::RgbImage::from_pixel(60, 40, image::Rgb([120, 45, 70]))
        .save(f.temp.path().join("sheet.png"))
        .unwrap();
    let hash = Sha256Digest::from_file(f.temp.path().join("sheet.png")).unwrap();
    let views = json!([
        {"view":"face_front","rect":[0,0,20,20]},
        {"view":"face_three_quarter","rect":[20,0,20,20]},
        {"view":"face_profile","rect":[40,0,20,20]},
        {"view":"body_front","rect":[0,20,20,20]},
        {"view":"body_side","rect":[20,20,20,20]},
        {"view":"body_back","rect":[40,20,20,20]}
    ]);
    write(
        f.temp.path().join("sheet.json"),
        &json!({
            "schema_version":1, "character_id":"character-1", "state_id":state,
            "revision":1,"era":"Synthetic chapter","identity":"Fixture appearance",
            "image":{"path":"sheet.png", "sha256":hash}, "views":views,
            "sources":[{"path":"sheet.png","sha256":hash,"locator":"fixture://cast-scope",
                "rights_basis":"original_creation","rights":"Synthetic audit fixture","views":views}],
            "reconstructed_views":[]
        }),
    );
    f.ok([
        "cast",
        "register",
        "--project",
        f.project_arg(),
        "--sheet",
        "sheet.json",
    ]);
}

fn approve(f: &Flow) {
    let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
    write(
        f.temp.path().join("approval.json"),
        &json!({
            "schema_version":1,"packet_sha256":packet["packet_sha256"],
            "human_id":"synthetic-fixture-reviewer","decision":"accept",
            "evidence":"Synthetic test receipt only; not a real human review"
        }),
    );
    f.ok([
        "cast",
        "human-approve",
        "--project",
        f.project_arg(),
        "--receipt",
        "approval.json",
    ]);
}

fn compose(f: &Flow) -> std::process::Output {
    support::run(
        f.temp.path(),
        ["compose", "--project", f.project_arg(), "--device", "cpu"],
    )
}

#[test]
fn approved_cast_does_not_authorize_another_state_of_the_same_character() {
    let f = Flow::new(1);
    register(&f, "summer");
    let pending = compose(&f);
    assert!(!pending.status.success());
    audit_log(
        "DEBUG",
        format!(
            "Pending approval correctly blocks composition: {}",
            String::from_utf8_lossy(&pending.stdout)
        ),
    );
    approve(&f);
    let status = f.ok(["cast", "status", "--project", f.project_arg()]);
    assert_eq!(status["status"], "accepted");
    // Follow the documented order: approve the cast before locking any palette.
    // The normal palette proposal and mask commands name this character's default state.
    f.lock_palette(1);
    f.build_masks(1);
    let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
    assert_eq!(packet["appearances"][0]["state_id"], "summer");
    let bible: Value = support::read(f.work.join("color-bible.json"));
    assert_eq!(bible["characters"][0]["state_id"], "default");
    assert!(
        bible["characters"][0]["swatches"]["cloth.base"]
            .get("materials")
            .is_none()
    );
    let result = compose(&f);
    audit_log(
        "INFO",
        format!(
            "Approved state=summer; rendered palette state=default; compose_exit={}; response={}",
            result.status,
            String::from_utf8_lossy(&result.stdout)
        ),
    );
    audit_log(
        "DEBUG",
        format!(
            "Project after composition: {}",
            serde_json::to_string(&f.project()).unwrap()
        ),
    );
    if result.status.success() {
        let page = &f.project().pages[0];
        let source = image::open(f.work.join(page.canonical_relpath.as_str()))
            .unwrap()
            .into_rgba8();
        let rendered_path = f.work.join(format!("rendered/{}.png", page.page_id));
        let rendered = image::open(&rendered_path).unwrap().into_rgba8();
        let changed = source
            .pixels()
            .zip(rendered.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > 0,
            "The observed composition must actually apply the unapproved state color"
        );
        audit_log(
            "WARNING",
            format!(
                "Accepted packet covers summer only, but {changed} source pixels were colored using default"
            ),
        );
        if let Ok(output) = std::env::var("AUDIT_CHARACTER_EVIDENCE_DIR") {
            let output = std::path::PathBuf::from(output);
            std::fs::create_dir_all(&output).unwrap();
            write(
                output.join("managed-cast-outcome.json"),
                &json!({
                    "approved_appearances":packet["appearances"],
                    "palette_state":bible["characters"][0]["state_id"],
                    "palette_character":bible["characters"][0]["character_id"],
                    "changed_pixels":changed,"cast_scope_active":f.project().cast_scope_active,
                    "rendered_rev":page.rendered_rev,"review_rev":page.review_rev,
                    "compose":serde_json::from_slice::<Value>(&result.stdout).unwrap()
                }),
            );
            source.save(output.join("source.png")).unwrap();
            std::fs::copy(rendered_path, output.join("rendered.png")).unwrap();
        }
    }
    assert!(
        !result.status.success(),
        "An accepted summer-only roster must not authorize the same named character's unapproved default appearance"
    );
}

#[test]
fn matching_approved_cast_and_legacy_manual_palette_controls() {
    for managed in [false, true] {
        let f = Flow::new(1);
        if managed {
            register(&f, "default");
            approve(&f);
        }
        f.lock_palette(1);
        f.build_masks(1);
        let result = compose(&f);
        audit_log(
            "INFO",
            format!(
                "Matching/legacy control: managed={managed}; exit={}; response={}",
                result.status,
                String::from_utf8_lossy(&result.stdout)
            ),
        );
        assert!(result.status.success());
    }
}
