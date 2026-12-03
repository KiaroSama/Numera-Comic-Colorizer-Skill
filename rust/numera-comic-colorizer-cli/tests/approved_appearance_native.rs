#[allow(dead_code)]
#[path = "support/approved_appearance.rs"]
mod approved_appearance;
#[allow(dead_code)]
#[path = "support/flow.rs"]
mod flow;
mod support;

use approved_appearance::{approve_appearance, saved_files};
use colorcore_rs::{linear_to_srgb_u8, srgb_u8_to_linear};
use colorizer_ir::{ColorBible, MaskSet};
use flow::{Flow, write};
use serde_json::{Value, json};
use std::{fs, process::Output};
use support::{read, run};

fn compose(f: &Flow) -> Output {
    run(
        f.temp.path(),
        ["compose", "--project", f.project_arg(), "--device", "cpu"],
    )
}

fn denied(output: Output, code: &str, messages: &[&str]) {
    assert!(
        !output.status.success(),
        "Unexpected composition result: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["code"], code, "{error}");
    let message = error["message"].as_str().unwrap();
    for expected in messages {
        assert!(message.contains(expected), "{error}");
    }
}

fn assert_missing_appearance(f: &Flow, pair: &str) {
    denied(
        compose(f),
        "MISSING_ARTIFACT",
        &["approved cast appearance", pair],
    );
}

fn set_roster(f: &Flow, roster: &Value) {
    write(f.temp.path().join("native-roster.json"), roster);
    f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "native-roster.json",
    ]);
}

fn decide_current_packet(f: &Flow, decision: &str) {
    let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
    write(
        f.temp.path().join("native-cast-decision.json"),
        &json!({
            "schema_version":1, "packet_sha256":packet["packet_sha256"],
            "human_id":"synthetic-fixture-reviewer", "decision":decision,
            "evidence":"Synthetic fixture receipt"
        }),
    );
    f.ok([
        "cast",
        "human-approve",
        "--project",
        f.project_arg(),
        "--receipt",
        "native-cast-decision.json",
    ]);
}

fn insert_manual_row(f: &Flow, character: &str) {
    let mut palette: ColorBible = read(f.work.join("color-bible.json"));
    let mut row = palette.characters[0].clone();
    row.character_id = character.into();
    palette.characters.push(row);
    write(f.temp.path().join("manual-palette.json"), &palette);
    f.ok([
        "palette",
        "revise",
        "--project",
        f.project_arg(),
        "--file",
        "manual-palette.json",
        "--character",
        character,
        "--state",
        "default",
    ]);
}

fn assert_manual_pixels(f: &Flow) {
    let project = f.project();
    let page = &project.pages[0];
    let render = f.work.join(format!("rendered/{}.png", page.page_id));
    let source = image::open(f.work.join(page.canonical_relpath.as_str()))
        .unwrap()
        .into_rgba8();
    let rendered = image::open(render).unwrap().into_rgba8();
    assert_eq!(source.dimensions(), rendered.dimensions());
    let masks: MaskSet = read(f.work.join(format!("masks/{}.json", page.page_id)));
    let protected = image::open(f.work.join(masks.p_relpath.as_str()))
        .unwrap()
        .into_luma8();
    let editable = image::open(f.work.join(masks.e_relpath.as_str()))
        .unwrap()
        .into_luma8();
    let mut edited = 0;
    let mut unchanged_protected = 0;
    for (x, y, before) in source.enumerate_pixels() {
        let after = rendered.get_pixel(x, y);
        if protected.get_pixel(x, y).0[0] != 0 {
            unchanged_protected += 1;
            assert_eq!(before, after);
        }
        if before != after {
            assert_ne!(editable.get_pixel(x, y).0[0], 0);
            edited += 1;
        }
    }
    assert!(edited > 0);
    assert!(unchanged_protected > 0);
    let red = linear_to_srgb_u8(srgb_u8_to_linear(240) * srgb_u8_to_linear(252));
    assert_eq!(rendered.get_pixel(16, 12).0, [red, 240, 240, 255]);
}

#[test]
fn native_compose_requires_the_exact_approved_state_for_manual_color() {
    let f = Flow::new(1);
    let initial = approve_appearance(&f, "summer");
    f.lock_palette(1);
    f.build_masks(1);
    let bible: ColorBible = read(f.work.join("color-bible.json"));
    assert_eq!(bible.characters[0].state_id, "default");
    assert!(
        bible.characters[0].swatches["cloth.base"]
            .materials
            .is_empty()
    );

    let project = fs::read(f.work.join("project.json")).unwrap();
    let registry = fs::read(f.work.join("references/cast/registry.json")).unwrap();
    let layers = saved_files(&f.work.join("layers"));
    let rendered = saved_files(&f.work.join("rendered"));
    assert_missing_appearance(&f, "character-1:default");
    assert_eq!(fs::read(f.work.join("project.json")).unwrap(), project);
    assert_eq!(
        fs::read(f.work.join("references/cast/registry.json")).unwrap(),
        registry
    );
    assert_eq!(saved_files(&f.work.join("layers")), layers);
    assert_eq!(saved_files(&f.work.join("rendered")), rendered);

    decide_current_packet(&f, "reject");
    denied(
        compose(&f),
        "CONFLICT",
        &["human cast approval is pending or rejected"],
    );
    set_roster(
        &f,
        &json!({
            "schema_version":1,
            "appearances":[{"character_id":"character-1","state_id":"default"}]
        }),
    );
    denied(
        compose(&f),
        "CONFLICT",
        &["human cast approval is pending or rejected"],
    );
    assert_ne!(approve_appearance(&f, "default"), initial);
    f.compose();
    assert_manual_pixels(&f);
}

#[test]
fn unmanaged_legacy_palette_keeps_manual_color() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    f.compose();
    assert_manual_pixels(&f);
}

#[test]
fn an_unused_library_row_only_requires_approval_when_activated() {
    let f = Flow::new(1);
    approve_appearance(&f, "default");
    f.lock_palette(1);
    insert_manual_row(&f, "library-character");
    f.build_masks(1);
    f.compose();
    assert_manual_pixels(&f);

    let id = f.project().pages[0].page_id.clone();
    f.resolve_masks(id.as_str(), "library-character");
    assert_missing_appearance(&f, "library-character:default");
}

#[test]
fn an_explicit_non_cast_prop_can_use_a_manual_swatch() {
    let f = Flow::new(1);
    set_roster(
        &f,
        &json!({
            "schema_version":1, "appearances":[],
            "non_cast_props":[{"character_id":"lantern","state_id":"default"}]
        }),
    );
    decide_current_packet(&f, "accept");
    f.lock_palette(1);
    insert_manual_row(&f, "lantern");
    let id = f.project().pages[0].page_id.clone();
    f.ok([
        "masks",
        "build",
        "--project",
        f.project_arg(),
        "--page",
        id.as_str(),
    ]);
    f.resolve_masks(id.as_str(), "lantern");
    f.compose();
    assert_manual_pixels(&f);
}

#[test]
fn a_later_unapproved_appearance_preserves_earlier_render_and_receipts() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    f.compose();
    f.review();
    approve_appearance(&f, "default");
    assert!(f.project().pages[0].rendered_rev.is_none());
    assert!(f.project().pages[1].rendered_rev.is_none());

    let checked_files = [
        "project.json",
        "palette-dependencies.json",
        "references/cast/registry.json",
        "review/ledger.json",
    ];
    let expected: Vec<_> = checked_files
        .iter()
        .map(|relative| fs::read(f.work.join(relative)).unwrap())
        .collect();
    let layers = saved_files(&f.work.join("layers"));
    let rendered = saved_files(&f.work.join("rendered"));
    assert!(!layers.is_empty() && !rendered.is_empty());
    assert_missing_appearance(&f, "character-2:default");
    for (relative, before) in checked_files.iter().zip(expected) {
        assert_eq!(
            fs::read(f.work.join(relative)).unwrap(),
            before,
            "{relative}"
        );
    }
    assert_eq!(saved_files(&f.work.join("layers")), layers);
    assert_eq!(saved_files(&f.work.join("rendered")), rendered);
}
