mod support;

use colorizer_ir::{
    MaskSet, Project, Sha256Digest, WorkRoot, cast::require_approval, load_project_unlocked,
    material_reference_id,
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
        let mut page = image::GrayImage::from_pixel(32, 24, image::Luma([235]));
        for x in 0..page.width() {
            page.put_pixel(x, 0, image::Luma([0]));
        }
        page.save(input.join("page.png")).unwrap();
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

fn accept(f: &Fixture) {
    write(f, "accept.json", &decision(&packet(f), "accept"));
    cast(f, "human-approve", "--receipt", "accept.json");
}

fn material_import(
    f: &Fixture,
    character: &str,
    state: &str,
    path: &str,
    crop: [u32; 4],
    success: bool,
) -> Value {
    write(
        f,
        "material.json",
        &json!({"schema_version":1,"parts":[{
            "character_id":character, "state_id":state, "part":"coat",
            "images":[{"path":path,"crop":crop}],
            "targets":[{"page_id":f.project().pages[0].page_id,"label":1}]
        }]}),
    );
    let response = support::run(
        f.temp.path(),
        [
            "references",
            "character-import",
            "--project",
            f.project_arg(),
            "--manifest",
            "material.json",
        ],
    );
    assert_eq!(
        response.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&response.stdout),
    );
    serde_json::from_slice(&response.stdout).unwrap()
}

#[test]
fn managed_material_import_requires_the_approved_identity_state_and_view_crop() {
    let f = Fixture::new();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    roster(&f, json!([{"character_id":"mira", "state_id":"winter"}]));
    write(&f, "model.json", &sheet(&f));
    cast(&f, "register", "--sheet", "model.json");
    material_import(&f, "mira", "winter", "sheet.png", [2, 2, 4, 4], false);
    accept(&f);
    image::RgbImage::from_pixel(60, 40, image::Rgb([12, 144, 78]))
        .save(f.temp.path().join("another.png"))
        .unwrap();
    for (character, state, filename, crop) in [
        ("mira", "winter", "another.png", [2, 2, 4, 4]),
        ("mira", "summer", "sheet.png", [2, 2, 4, 4]),
        ("other", "winter", "sheet.png", [2, 2, 4, 4]),
        ("mira", "winter", "sheet.png", [18, 2, 4, 4]),
    ] {
        material_import(&f, character, state, filename, crop, false);
        assert!(!f.work.join("references/palette-proposal.json").exists());
    }
    let result = material_import(&f, "mira", "winter", "sheet.png", [2, 2, 4, 4], true);
    assert_eq!(
        result["proposal"]["characters"][0]["swatches"]["coat"]["srgb"],
        json!([120, 45, 70])
    );
    f.ok(["palette", "lock", "--project", f.project_arg()]);
}

#[test]
fn an_explicit_non_cast_prop_can_use_its_own_reference() {
    let f = Fixture::new();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    write(
        &f,
        "roster.json",
        &json!({"schema_version":1,"appearances":[],
            "non_cast_props":[{"character_id":"lantern","state_id":"brass"}]}),
    );
    cast(&f, "scope", "--roster", "roster.json");
    accept(&f);
    sheet(&f);
    let result = material_import(&f, "lantern", "brass", "sheet.png", [0, 0, 5, 5], true);
    assert_eq!(
        result["proposal"]["characters"][0]["character_id"],
        "lantern"
    );
    f.ok(["palette", "lock", "--project", f.project_arg()]);
}

#[test]
fn palette_lock_rejects_an_unrelated_patch_with_a_forged_approved_source_digest() {
    let f = Fixture::new();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    image::RgbImage::from_pixel(60, 40, image::Rgb([12, 144, 78]))
        .save(f.temp.path().join("another.png"))
        .unwrap();
    let crop = [2, 2, 4, 4];
    let mut proposal =
        material_import(&f, "mira", "winter", "another.png", crop, true)["proposal"].clone();
    roster(&f, json!([{"character_id":"mira", "state_id":"winter"}]));
    let model = sheet(&f);
    write(&f, "model.json", &model);
    cast(&f, "register", "--sheet", "model.json");
    accept(&f);

    let source = Sha256Digest::new(model["image"]["sha256"].as_str().unwrap()).unwrap();
    let id = material_reference_id("mira", "winter", "coat", &source, crop).unwrap();
    let state = &mut proposal["characters"][0];
    let swatch = &mut state["swatches"]["coat"];
    swatch["materials"][0]["source_sha256"] = json!(source);
    swatch["materials"][0]["ref_id"] = json!(id);
    swatch["evidence_ids"][0] = json!(id);
    state["anchors"][0]["reference_id"] = json!(id);
    let bank_path = f.work.join("references/bank.json");
    let mut bank: Value = support::read(&bank_path);
    bank["records"][0]["ref_id"] = json!(id);
    fs::write(bank_path, serde_json::to_vec(&bank).unwrap()).unwrap();
    write(&f, "altered.json", &proposal);
    let rejected = support::run(
        f.temp.path(),
        [
            "palette",
            "lock",
            "--project",
            f.project_arg(),
            "--file",
            "altered.json",
        ],
    );
    assert!(!rejected.status.success());
    assert!(!f.work.join("color-bible.json").exists());
}

#[test]
fn replacement_can_swap_two_targets_on_one_appearance_and_clear_the_last_target() {
    let f = Fixture::new();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let project = f.project();
    let page = &project.pages[0];
    let masks: MaskSet = support::read(f.work.join(format!("masks/{}.json", page.page_id)));
    let plane = |path: &colorizer_ir::RelativeWorkPath| {
        image::open(f.work.join(path.as_str()))
            .unwrap()
            .into_luma8()
            .into_raw()
    };
    let e = plane(&masks.e_relpath);
    let labels: Vec<_> = e
        .iter()
        .enumerate()
        .map(|(i, value)| {
            if *value == 0 {
                0
            } else {
                1 + i % page.width as usize / (page.width as usize / 2)
            }
        })
        .collect();
    write(
        &f,
        "labels.json",
        &json!({
            "width":page.width,"height":page.height,"p":plane(&masks.p_relpath),
            "e":e,"u":plane(&masks.u_relpath),"a":plane(&masks.a_relpath),"r":labels
        }),
    );
    f.ok([
        "masks",
        "revise",
        "--project",
        f.project_arg(),
        "--page",
        page.page_id.as_str(),
        "--override",
        "labels.json",
    ]);
    sheet(&f);
    let part = |name, targets| {
        json!({"character_id":"mira","state_id":"winter","part":name,
        "images":[{"path":"sheet.png","crop":[0,0,4,4]}],"replace_targets":true,"targets":targets})
    };
    let target = |label| json!([{"page_id":page.page_id,"label":label}]);
    let submit = |parts| {
        write(&f, "swap.json", &json!({"schema_version":1,"parts":parts}));
        f.ok([
            "references",
            "character-import",
            "--project",
            f.project_arg(),
            "--manifest",
            "swap.json",
        ])
    };
    submit(vec![part("coat", target(1)), part("hat", target(2))]);
    f.ok(["palette", "lock", "--project", f.project_arg()]);
    submit(vec![part("coat", target(2)), part("hat", target(1))]);
    let result = f.ok(["palette", "rebind-materials", "--project", f.project_arg()]);
    let state = &result["palette"]["characters"][0];
    assert_eq!(state["anchors"][0]["swatch_key"], "hat");
    assert_eq!(state["anchors"][1]["swatch_key"], "coat");
    submit(vec![part("hat", json!([]))]);
    let result = f.ok(["palette", "rebind-materials", "--project", f.project_arg()]);
    let state = &result["palette"]["characters"][0];
    assert_eq!(state["anchors"].as_array().unwrap().len(), 1);
    assert_eq!(state["anchors"][0]["swatch_key"], "coat");
    assert!(state["swatches"]["hat"].is_object());
}

#[test]
fn a_conflicting_cast_source_leaves_no_new_sheet_asset() {
    let f = Fixture::new();
    roster(&f, json!([{"character_id":"mira", "state_id":"winter"}]));
    let mut model = sheet(&f);
    let original = f.temp.path().join("another.png");
    image::RgbImage::from_pixel(60, 40, image::Rgb([12, 144, 78]))
        .save(&original)
        .unwrap();
    let other_digest = Sha256Digest::from_file(original).unwrap();
    model["sources"][0]["path"] = json!("another.png");
    model["sources"][0]["sha256"] = json!(other_digest);
    let stored_source = f.work.join(format!("references/cast/{other_digest}.png"));
    fs::write(&stored_source, b"existing mismatched asset").unwrap();
    write(&f, "model.json", &model);
    cast_fails(&f, "register", "--sheet", "model.json");
    let approved = model["image"]["sha256"].as_str().unwrap();
    assert!(
        !f.work
            .join(format!("references/cast/{approved}.png"))
            .exists()
    );
    assert_eq!(
        fs::read(stored_source).unwrap(),
        b"existing mismatched asset"
    );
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

#[test]
fn correspondence_requires_the_current_cast_packet_and_an_authorized_view() {
    let f = Fixture::new();
    f.ok(["masks", "build", "--project", f.project_arg()]);
    let id = f.project().pages[0].page_id.clone();
    let appearances = json!([{"character_id":"mira","state_id":"winter"}]);
    roster(&f, appearances.clone());
    write(&f, "sheet.json", &sheet(&f));
    cast(&f, "register", "--sheet", "sheet.json");
    let cast_packet = packet(&f);
    let sheet = &cast_packet["sheets"][0]["sheet"]["image"];
    let mut catalog = json!({"schema_version":1,"sources":[{"reference_id":"mira-winter","character_id":"mira",
        "state_id":"winter","path":sheet["path"],"sha256":sheet["sha256"]}]});
    write(&f, "catalog.json", &catalog);
    let args = [
        "references",
        "correspondence-prepare",
        "--project",
        f.project_arg(),
        "--page",
        id.as_str(),
        "--sources",
        "catalog.json",
    ];
    assert!(!support::run(f.temp.path(), args).status.success());
    accept(&f);
    catalog["sources"][0]["state_id"] = json!("summer");
    write(&f, "catalog.json", &catalog);
    assert!(!support::run(f.temp.path(), args).status.success());
    catalog["sources"][0]["state_id"] = json!("winter");
    write(&f, "catalog.json", &catalog);
    let receipt = f.ok(args);
    let request: Value = support::read(f.work.join(receipt["request_path"].as_str().unwrap()));
    assert_eq!(request["cast_packet_sha256"], cast_packet["packet_sha256"]);
    assert_eq!(
        request["references"][0]["approved_views"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    let region = &request["pages"][0]["regions"][0];
    let mut proposal = json!({"schema_version":1,"request_id":receipt["request_id"],"request_sha256":receipt["request_sha256"],
        "assignments":[{"decision":"proposed","page_id":id,"label":region["label"],"page_point":region["interior"],
        "character_id":"mira","state_id":"winter","part":"coat","references":[{"reference_id":"mira-winter","crop":[18,2,4,4]}],
        "reason":"Coat matches the approved sheet."}],"unresolved":[]});
    let submit = |proposal: &Value| {
        write(&f, "proposal.json", proposal);
        support::run(
            f.temp.path(),
            [
                "references",
                "correspondence-import",
                "--project",
                f.project_arg(),
                "--proposal",
                "proposal.json",
            ],
        )
    };
    assert!(!submit(&proposal).status.success());
    proposal["assignments"][0]["references"][0]["crop"] = json!([2, 2, 4, 4]);
    write(
        &f,
        "expanded.json",
        &json!({"schema_version":1,"appearances":appearances,"non_cast_props":[{"character_id":"lantern","state_id":"brass"}]}),
    );
    cast(&f, "scope", "--roster", "expanded.json");
    accept(&f);
    let rejection = submit(&proposal);
    assert!(!rejection.status.success());
    assert!(String::from_utf8_lossy(&rejection.stdout).contains("stale correspondence"));
    assert!(!f.work.join("references/palette-proposal.json").exists());
    let refreshed = f.ok(args);
    proposal["request_id"] = refreshed["request_id"].clone();
    proposal["request_sha256"] = refreshed["request_sha256"].clone();
    let accepted = submit(&proposal);
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stdout)
    );
    assert!(f.project().color_bible_rev.is_none());
}
