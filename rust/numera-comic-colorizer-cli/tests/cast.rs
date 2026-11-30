mod support;

use colorizer_ir::{
    Project, Sha256Digest, WorkRoot, cast::require_approval, load_project_unlocked,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use tempfile::TempDir;

struct Fixture {
    temp: TempDir,
    work: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let (temp, input) = support::chapter().unwrap();
        image::GrayImage::from_pixel(32, 24, image::Luma([235]))
            .save(input.join("page.png"))
            .unwrap();
        support::ok(
            temp.path(),
            ["import", input.to_str().unwrap(), "--out", "Story"],
        );
        Self {
            work: temp.path().join("Story/work"),
            temp,
        }
    }

    fn project_arg(&self) -> &str {
        "Story"
    }

    fn project(&self) -> Project {
        support::read(self.work.join("project.json"))
    }

    fn ok<const N: usize>(&self, args: [&str; N]) -> Value {
        support::ok(self.temp.path(), args)
    }
}

fn cast(f: &Fixture, action: &str, flag: &str, file: &str) -> Value {
    f.ok(["cast", action, "--project", f.project_arg(), flag, file])
}

fn cast_fails(f: &Fixture, action: &str, flag: &str, file: &str) {
    let result = support::run(
        f.temp.path(),
        ["cast", action, "--project", f.project_arg(), flag, file],
    );
    assert!(
        !result.status.success(),
        "{action} unexpectedly accepted {file}"
    );
}

fn write(f: &Fixture, name: &str, value: &Value) {
    fs::write(f.temp.path().join(name), serde_json::to_vec(value).unwrap()).unwrap();
}

fn roster(f: &Fixture, appearances: Value) {
    write(
        f,
        "roster.json",
        &json!({"schema_version": 1, "appearances": appearances}),
    );
    cast(f, "scope", "--roster", "roster.json");
}

fn sheet(f: &Fixture) -> Value {
    let image = f.temp.path().join("sheet.png");
    image::RgbImage::from_pixel(60, 40, image::Rgb([120, 45, 70]))
        .save(&image)
        .unwrap();
    let hash = Sha256Digest::from_file(image).unwrap();
    let views = json!([
        {"view":"face_front","rect":[0,0,20,20]},
        {"view":"face_three_quarter","rect":[20,0,20,20]},
        {"view":"face_profile","rect":[40,0,20,20]},
        {"view":"body_front","rect":[0,20,20,20]},
        {"view":"body_side","rect":[20,20,20,20]},
        {"view":"body_back","rect":[40,20,20,20]}
    ]);
    json!({
        "schema_version":1,
        "character_id":"mira",
        "state_id":"winter",
        "revision":1,
        "era":"Chapter one",
        "identity":"Mira wearing her winter coat",
        "image":{"path":"sheet.png","sha256":hash},
        "views":views,
        "sources":[{
            "path":"sheet.png","sha256":hash,"locator":"fixture://Mira",
            "rights_basis":"original_creation","rights":"Synthetic fixture","views":views
        }],
        "reconstructed_views":[]
    })
}

fn packet(f: &Fixture) -> Value {
    f.ok(["cast", "approval-packet", "--project", f.project_arg()])
}

fn decision(packet: &Value, response: &str) -> Value {
    json!({
        "schema_version":1,
        "packet_sha256":packet["packet_sha256"],
        "human_id":"fixture-reader",
        "decision":response,
        "evidence":format!("Fixture reader gave the explicit decision {response}.")
    })
}

#[test]
fn incomplete_coverage_and_invalid_geometry_cannot_register_a_sheet() {
    let f = Fixture::new();
    roster(&f, json!([{"character_id":"mira", "state_id":"winter"}]));
    let mut model = sheet(&f);
    let mut sources = model["sources"].clone();
    sources[0]["views"].as_array_mut().unwrap().pop();
    write(
        &f,
        "plan.json",
        &json!({"schema_version":1,"character_id":"mira","state_id":"winter","sources":sources}),
    );
    let plan = cast(&f, "plan", "--manifest", "plan.json");
    assert_eq!(plan["mode"], "complete_missing");
    assert_eq!(plan["missing_views"], json!(["body_back"]));
    model["sources"] = sources;
    write(&f, "model.json", &model);
    cast_fails(&f, "register", "--sheet", "model.json");

    model["reconstructed_views"] = json!(["body_back"]);
    let expected_back = model["views"][5]["rect"].clone();
    for bad in [
        json!([20, 20, 20, 20]),
        json!([40, 20, 21, 20]),
        json!([40, 20, 0, 20]),
    ] {
        model["views"][5]["rect"] = bad;
        write(&f, "model.json", &model);
        cast_fails(&f, "register", "--sheet", "model.json");
    }

    model["views"][5]["rect"] = expected_back;
    write(&f, "model.json", &model);
    cast(&f, "register", "--sheet", "model.json");
    let review = packet(&f);
    let saved = f.work.join(
        review["sheets"][0]["sheet"]["image"]["path"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(
        fs::read(saved).unwrap(),
        fs::read(f.temp.path().join("sheet.png")).unwrap()
    );
}

#[test]
fn approval_rejects_replays_changed_sheets_and_tampered_bytes() {
    let f = Fixture::new();
    let root = WorkRoot::open(f.work.parent().unwrap()).unwrap();
    let require = || {
        let _lock = root.lock().unwrap();
        require_approval(&root, &load_project_unlocked(&root).unwrap())
    };
    assert_eq!(require().unwrap(), None);
    roster(&f, json!([{"character_id":"mira", "state_id":"winter"}]));
    assert!(require().is_err());
    let mut model = sheet(&f);
    write(&f, "model.json", &model);
    cast(&f, "register", "--sheet", "model.json");
    let first = packet(&f);
    let old = decision(&first, "accept");
    write(&f, "accept.json", &old);
    cast(&f, "human-approve", "--receipt", "accept.json");
    assert_eq!(
        require().unwrap().unwrap().as_str(),
        first["packet_sha256"].as_str().unwrap()
    );

    write(&f, "reject.json", &decision(&first, "reject"));
    cast(&f, "human-approve", "--receipt", "reject.json");
    cast_fails(&f, "human-approve", "--receipt", "accept.json");
    assert!(require().is_err());
    assert_ne!(first["packet_sha256"], packet(&f)["packet_sha256"]);

    model["revision"] = json!(2);
    write(&f, "model.json", &model);
    cast(&f, "register", "--sheet", "model.json");
    let second = packet(&f);
    assert_ne!(first["packet_sha256"], second["packet_sha256"]);
    write(&f, "accept.json", &decision(&second, "accept"));
    cast(&f, "human-approve", "--receipt", "accept.json");
    let saved = f.work.join(
        second["sheets"][0]["sheet"]["image"]["path"]
            .as_str()
            .unwrap(),
    );
    fs::write(saved, b"tampered").unwrap();
    assert!(require().is_err());
}

#[test]
fn explicit_empty_cast_still_needs_human_approval() {
    let f = Fixture::new();
    let root = WorkRoot::open(f.work.parent().unwrap()).unwrap();
    roster(&f, json!([]));
    assert!(require_approval(&root, &f.project()).is_err());
    let empty = packet(&f);
    assert_eq!(empty["sheets"], json!([]));
    write(&f, "accept.json", &decision(&empty, "accept"));
    cast(&f, "human-approve", "--receipt", "accept.json");
    assert!(require_approval(&root, &f.project()).unwrap().is_some());
    assert!(f.project().cast_scope_active);
    let project = f.project();
    let canonical = root.resolve(&project.pages[0].canonical_relpath).unwrap();
    let original = fs::read(&canonical).unwrap();
    fs::write(&canonical, b"changed canonical source").unwrap();
    assert!(require_approval(&root, &project).is_err());
    fs::write(&canonical, original).unwrap();
    fs::remove_file(f.work.join("references/cast/registry.json")).unwrap();
    assert!(require_approval(&root, &f.project()).is_err());
}
