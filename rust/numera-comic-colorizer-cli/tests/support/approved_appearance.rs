use crate::flow::{Flow, write};
use colorizer_ir::Sha256Digest;
use serde_json::json;
use std::{collections::BTreeMap, ffi::OsString, fs, path::Path};

pub fn approve_appearance(f: &Flow, state: &str) -> Sha256Digest {
    let root = f.temp.path();
    let project = f.project_arg();
    write(
        root.join("appearance-roster.json"),
        &json!({"schema_version":1,
            "appearances":[{"character_id":"character-1","state_id":state}]}),
    );
    f.ok([
        "cast",
        "scope",
        "--project",
        project,
        "--roster",
        "appearance-roster.json",
    ]);
    image::RgbImage::from_pixel(60, 40, image::Rgb([120, 45, 70]))
        .save(root.join("appearance-sheet.png"))
        .unwrap();
    let hash = Sha256Digest::from_file(root.join("appearance-sheet.png")).unwrap();
    let views = json!([
        {"view":"face_front","rect":[0,0,20,20]},
        {"view":"face_three_quarter","rect":[20,0,20,20]},
        {"view":"face_profile","rect":[40,0,20,20]},
        {"view":"body_front","rect":[0,20,20,20]},
        {"view":"body_side","rect":[20,20,20,20]},
        {"view":"body_back","rect":[40,20,20,20]}
    ]);
    write(
        root.join("appearance-sheet.json"),
        &json!({
            "schema_version":1, "character_id":"character-1", "state_id":state,
            "revision":1, "era":"Synthetic chapter", "identity":"Fixture appearance",
            "image":{"path":"appearance-sheet.png","sha256":hash},"views":views,
            "sources":[{"path":"appearance-sheet.png","sha256":hash,
                "locator":"fixture://cast-scope","rights_basis":"original_creation",
                "rights":"Synthetic fixture","views":views}],
            "reconstructed_views":[]
        }),
    );
    f.ok([
        "cast",
        "register",
        "--project",
        project,
        "--sheet",
        "appearance-sheet.json",
    ]);
    let packet = f.ok(["cast", "approval-packet", "--project", project]);
    assert_eq!(packet["appearances"][0]["state_id"], state);
    write(
        root.join("appearance-approval.json"),
        &json!({
            "schema_version":1,"packet_sha256":packet["packet_sha256"],
            "human_id":"synthetic-fixture-reviewer","decision":"accept",
            "evidence":"Synthetic test receipt only"
        }),
    );
    f.ok([
        "cast",
        "human-approve",
        "--project",
        project,
        "--receipt",
        "appearance-approval.json",
    ]);
    assert_eq!(
        f.ok(["cast", "status", "--project", project])["status"],
        "accepted"
    );
    Sha256Digest::new(packet["packet_sha256"].as_str().unwrap()).unwrap()
}

pub fn saved_files(dir: &Path) -> BTreeMap<OsString, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
        .collect()
}
