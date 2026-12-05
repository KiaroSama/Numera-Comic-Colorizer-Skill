use crate::{flow::write, support};
use colorizer_host::{PromptPack, RouteSelection, build_prompt_pack, build_repair_prompt};
use colorizer_ir::{RegionId, RenderJobRequest, Sha256Digest};
use image::{Rgb, RgbImage, Rgba};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::PathBuf};
use tempfile::TempDir;

const ROUTE: RouteSelection = RouteSelection::SourceConditionedLocalMask;

struct Fixture {
    temp: TempDir,
    work: PathBuf,
    palette: Value,
    jobs: Vec<Value>,
}

fn setup(pages: usize, swapped: bool, repeat_patch: bool, two_crops: bool) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path();
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/character-correspondence/page.png");
    let source = image::open(&example).unwrap().to_rgba8();
    let ink_alpha = source.get_pixel(0, 0)[3];
    let input = cwd.join("input");
    fs::create_dir(&input).unwrap();
    for (index, first_pixel) in (0..pages).zip(0_u8..) {
        let mut page = source.clone();
        page.put_pixel(
            0,
            0,
            Rgba([first_pixel, first_pixel, first_pixel, ink_alpha]),
        );
        page.save(input.join(format!("page-{index}.png"))).unwrap();
    }
    support::ok(cwd, ["import", input.to_str().unwrap(), "--out", "Book"]);
    support::ok(cwd, ["masks", "build", "--project", "Book"]);
    let work = cwd.join("Book/work");
    let sheet = work.join("references/sheet.png");
    RgbImage::from_fn(8, 4, |x, y| {
        let high = (if x < 4 || repeat_patch { x + y } else { x }) % 2;
        Rgb([180, 67 + 20 * high as u8, 65])
    })
    .save(&sheet)
    .unwrap();
    write(
        cwd.join("catalog.json"),
        &json!({"schema_version":1,"sources":[{
            "reference_id":"mira-winter","character_id":"mira","state_id":"winter",
            "path":"references/sheet.png","sha256":Sha256Digest::from_file(sheet).unwrap()
        }]}),
    );
    let packet = if pages == 1 {
        support::ok(
            cwd,
            [
                "references",
                "correspondence-prepare",
                "--project",
                "Book",
                "--sources",
                "catalog.json",
                "--page",
                "p00001",
            ],
        )
    } else {
        support::ok(
            cwd,
            [
                "references",
                "correspondence-prepare",
                "--project",
                "Book",
                "--sources",
                "catalog.json",
                "--page",
                "p00001",
                "--page",
                "p00002",
            ],
        )
    };
    let request: Value = support::read(work.join(packet["request_path"].as_str().unwrap()));
    let mut assignments = Vec::new();
    let mut unresolved = Vec::new();
    for (page_index, page) in request["pages"].as_array().unwrap().iter().enumerate() {
        let regions = page["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 3);
        for (index, region) in regions[..2].iter().enumerate() {
            let second_crop = two_crops && ((page_index + index == 1) != swapped);
            assignments.push(json!({
                "decision":"proposed","page_id":page["page_id"],"label":region["label"],
                "character_id":"mira","state_id":"winter","part":"coat",
                "references":[{"reference_id":"mira-winter","crop":[if second_crop {4} else {0},0,4,4]}],
                "page_point":region["interior"],"reason":"Use the reviewed coat material."
            }));
        }
        unresolved.push(json!({
            "page_id":page["page_id"],"label":regions[2]["label"],
            "reason":"The third region is outside this review."
        }));
    }
    write(
        cwd.join("result.json"),
        &json!({
            "schema_version":1,"request_id":packet["request_id"],"request_sha256":packet["request_sha256"],
            "assignments":assignments,"unresolved":unresolved
        }),
    );
    support::ok(
        cwd,
        [
            "references",
            "correspondence-import",
            "--project",
            "Book",
            "--proposal",
            "result.json",
        ],
    );
    let palette = support::ok(cwd, ["palette", "lock", "--project", "Book"])["palette"].clone();
    let mut caps: Value = serde_json::from_str(include_str!(
        "../../../../examples/host-exchange/work/host-capabilities.json"
    ))
    .unwrap();
    caps["max_references"] = json!(if repeat_patch { 1 } else { 2 });
    write(cwd.join("caps.json"), &caps);
    let jobs = support::ok(
        cwd,
        [
            "jobs",
            "prepare",
            "--project",
            "Book",
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ],
    );
    Fixture {
        temp,
        work,
        palette,
        jobs: jobs.as_array().unwrap().clone(),
    }
}

fn prompt_rows(prompt: &str) -> Value {
    let (_, body) = prompt
        .split_once("Use the supplied reference bindings and color data: ")
        .unwrap();
    let (data, _) = body
        .split_once(". When a source crop is supplied:")
        .unwrap();
    serde_json::from_str::<Value>(data).unwrap()["colors"].clone()
}

fn selection(fixture: &Fixture, job: &Value) -> Vec<Value> {
    let typed: RenderJobRequest = serde_json::from_value(job.clone()).unwrap();
    let prompt: PromptPack = support::read(
        fixture
            .work
            .join(format!("jobs/{}.prompt.json", typed.render_job_id)),
    );
    let mappings = job["region_mappings"].as_array().unwrap();
    assert_eq!(prompt_rows(&prompt.prompt), job["region_mappings"]);
    for mapping in mappings {
        let anchor = fixture.palette["characters"][0]["anchors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|anchor| {
                anchor["scope"]["page_id"] == job["page_id"]
                    && anchor["target_region_id"] == mapping["region_id"]
            })
            .unwrap();
        assert!(anchor["verified"].as_bool().unwrap());
        assert_eq!(mapping["selected_material_ref_id"], anchor["reference_id"]);
        assert_eq!(
            mapping["target"]["labels_sha256"],
            anchor["scope"]["target"]["labels_sha256"]
        );
        let labels = mapping["target"]["labels_relpath"].as_str().unwrap();
        assert_eq!(
            mapping["target"]["labels_sha256"],
            json!(Sha256Digest::from_file(fixture.work.join(labels)).unwrap())
        );
        let repair = build_repair_prompt(
            &typed,
            ROUTE,
            &RegionId::new(mapping["region_id"].as_str().unwrap()).unwrap(),
            &Sha256Digest::from_bytes(b"repair proof"),
        )
        .unwrap();
        assert_eq!(prompt_rows(&repair.prompt), json!([mapping]));
    }
    mappings
        .iter()
        .map(|mapping| mapping["selected_material_ref_id"].clone())
        .collect()
}

#[test]
fn swapped_crops_reach_the_normal_and_region_repair_prompts() {
    let first = setup(1, false, false, true);
    let swapped = setup(1, true, false, true);
    let [a] = first.jobs.as_slice() else {
        panic!("expected one source page")
    };
    let [b] = swapped.jobs.as_slice() else {
        panic!("expected one source page")
    };
    let selected_a = selection(&first, a);
    let selected_b = selection(&swapped, b);
    assert_ne!(selected_a[0], selected_a[1]);
    assert_eq!(selected_a, [selected_b[1].clone(), selected_b[0].clone()]);
    assert_eq!(a["references"], b["references"]);
    assert_ne!(a["prompt_text"], b["prompt_text"]);
}

#[test]
fn repeated_page_labels_preserve_both_associations_to_one_attachment() {
    let fixture = setup(2, false, true, true);
    let [first, second] = fixture.jobs.as_slice() else {
        panic!("expected two source pages")
    };
    assert_ne!(first["page_id"], second["page_id"]);
    let a = selection(&fixture, first);
    let b = selection(&fixture, second);
    assert_eq!(a, [b[1].clone(), b[0].clone()]);
    assert_ne!(a[0], a[1]);
    for job in &fixture.jobs {
        let refs = job["references"].as_array().unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(
            refs.iter()
                .map(|r| (r["relpath"].as_str(), r["sha256"].as_str()))
                .collect::<BTreeSet<_>>()
                .len(),
            1
        );
        assert_eq!(
            refs.iter()
                .map(|r| r["ref_id"].as_str())
                .collect::<BTreeSet<_>>()
                .len(),
            2
        );
    }
}

fn record_job(fixture: &Fixture, job: &mut Value) {
    let typed: RenderJobRequest = serde_json::from_value(job.clone()).unwrap();
    let prompt = build_prompt_pack(&typed, ROUTE).unwrap();
    job["prompt_text"] = json!(prompt.prompt);
    let path = fixture.work.join("jobs");
    write(path.join(format!("{}.json", typed.render_job_id)), job);
    write(
        path.join(format!("{}.prompt.json", typed.render_job_id)),
        &prompt,
    );
}

#[test]
fn an_inconsistent_or_ambiguous_request_cannot_spend_an_attempt() {
    let fixture = setup(1, false, false, true);
    let original = &fixture.jobs[0];
    let id = original["render_job_id"].as_str().unwrap();
    let history = fixture.work.join(format!("jobs/{id}.attempts.json"));
    let begin = [
        "jobs",
        "begin-attempt",
        "--project",
        "Book",
        "--job",
        id,
        "--capabilities",
        "caps.json",
    ];
    for (primary, truncate, reason) in [
        (
            Some(json!("material-unattached")),
            false,
            "unbound selected material",
        ),
        (
            Some(original["region_mappings"][1]["selected_material_ref_id"].clone()),
            false,
            "approved region",
        ),
        (None, false, "ambiguous legacy material selection"),
        (None, true, "prepare a new job"),
    ] {
        let mut job = original.clone();
        let row = job["region_mappings"][0].as_object_mut().unwrap();
        match primary {
            Some(id) => {
                row.insert("selected_material_ref_id".into(), id);
            }
            None => {
                row.remove("selected_material_ref_id");
            }
        }
        if truncate {
            row.get_mut("materials")
                .unwrap()
                .as_array_mut()
                .unwrap()
                .truncate(1);
        }
        record_job(&fixture, &mut job);
        let rejected = support::run(fixture.temp.path(), begin);
        assert!(!rejected.status.success());
        assert!(
            String::from_utf8_lossy(&rejected.stdout).contains(reason),
            "{rejected:?}"
        );
        assert!(!history.exists());
    }
    let mut missing = original.clone();
    let row = missing["region_mappings"][0].as_object_mut().unwrap();
    row.remove("selected_material_ref_id");
    row.remove("materials");
    record_job(&fixture, &mut missing);
    let rejected = support::run(fixture.temp.path(), begin);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("prepare a new job"));
    assert!(!history.exists());

    let mut changed_patch = original.clone();
    let selected = original["region_mappings"][0]["selected_material_ref_id"].clone();
    let replacement = original["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reference| reference["ref_id"] != selected)
        .unwrap();
    for row in changed_patch["region_mappings"].as_array_mut().unwrap() {
        for material in row["materials"].as_array_mut().unwrap() {
            if material["ref_id"] == selected {
                material["patch_sha256"] = replacement["sha256"].clone();
            }
        }
    }
    for reference in changed_patch["references"].as_array_mut().unwrap() {
        if reference["ref_id"] == selected {
            reference["relpath"] = replacement["relpath"].clone();
            reference["sha256"] = replacement["sha256"].clone();
        }
    }
    record_job(&fixture, &mut changed_patch);
    let rejected = support::run(fixture.temp.path(), begin);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("approved region"));
    assert!(!history.exists());

    let mut original = original.clone();
    record_job(&fixture, &mut original);
    assert_eq!(
        support::ok(fixture.temp.path(), begin)["attempt_id"],
        "attempt-0001"
    );
}

#[test]
fn removing_all_material_evidence_cannot_spend_an_attempt() {
    let fixture = setup(1, false, false, true);
    let original = &fixture.jobs[0];
    let id = original["render_job_id"].as_str().unwrap();
    let history = fixture.work.join(format!("jobs/{id}.attempts.json"));
    let begin = [
        "jobs",
        "begin-attempt",
        "--project",
        "Book",
        "--job",
        id,
        "--capabilities",
        "caps.json",
    ];
    let mut stripped = original.clone();
    for row in stripped["region_mappings"].as_array_mut().unwrap() {
        let row = row.as_object_mut().unwrap();
        row.remove("selected_material_ref_id");
        row.remove("materials");
        row.remove("target");
    }
    stripped["references"] = json!([]);
    let mut all_missing = stripped.clone();
    all_missing["region_mappings"] = json!([]);
    let mut one_missing = original.clone();
    one_missing["region_mappings"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    for mut job in [stripped, all_missing, one_missing] {
        record_job(&fixture, &mut job);
        let rejected = support::run(fixture.temp.path(), begin);
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stdout).contains("approved material for region"));
        assert!(!history.exists());
    }

    record_job(&fixture, &mut original.clone());
    let palette = fixture.work.join("color-bible.json");
    let saved = fixture.temp.path().join("saved-palette.json");
    fs::rename(&palette, &saved).unwrap();
    let rejected = support::run(fixture.temp.path(), begin);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("current locked palette"));
    assert!(!history.exists());
    fs::rename(saved, palette).unwrap();
    assert_eq!(
        support::ok(fixture.temp.path(), begin)["attempt_id"],
        "attempt-0001"
    );
}

#[test]
fn a_legacy_request_with_one_unambiguous_material_remains_usable() {
    let fixture = setup(1, false, false, false);
    let mut job = fixture.jobs[0].clone();
    let id = job["render_job_id"].as_str().unwrap().to_owned();
    for row in job["region_mappings"].as_array_mut().unwrap() {
        row.as_object_mut()
            .unwrap()
            .remove("selected_material_ref_id");
        assert_eq!(row["materials"].as_array().unwrap().len(), 1);
    }
    record_job(&fixture, &mut job);
    let attempt = support::ok(
        fixture.temp.path(),
        [
            "jobs",
            "begin-attempt",
            "--project",
            "Book",
            "--job",
            &id,
            "--capabilities",
            "caps.json",
        ],
    );
    assert_eq!(attempt["attempt_id"], "attempt-0001");
}

#[test]
fn recovery_separates_replaced_material_jobs_from_live_attempts() {
    let fixture = setup(1, false, false, true);
    let cwd = fixture.temp.path();
    let current_id = fixture.jobs[0]["render_job_id"].as_str().unwrap();
    let jobs = fixture.work.join("jobs");
    let mut legacy = fixture.jobs[0].clone();
    let id = "job-legacy-multi";
    legacy["render_job_id"] = json!(id);
    for mapping in legacy["region_mappings"].as_array_mut().unwrap() {
        mapping
            .as_object_mut()
            .unwrap()
            .remove("selected_material_ref_id");
    }
    record_job(&fixture, &mut legacy);
    let saved = fs::read(jobs.join(format!("{id}.json"))).unwrap();
    for suffix in [".json", ".prompt.json"] {
        fs::remove_file(jobs.join(format!("{current_id}{suffix}"))).unwrap();
    }
    let status = |command| support::ok(cwd, [command, "--project", "Book"])["recovery"].clone();
    let before = status("resume");
    assert_eq!(before["ready_job_ids"], json!([]));
    assert_eq!(before["blocked_job_ids"], json!([id]));
    assert!(
        before["blocked_job_reasons"][id]
            .as_str()
            .unwrap()
            .contains("ambiguous")
    );
    let jobs_again = support::ok(
        cwd,
        [
            "jobs",
            "prepare",
            "--project",
            "Book",
            "--capabilities",
            "caps.json",
            "--mode",
            "smooth-field",
        ],
    );
    assert_eq!(jobs_again[0]["render_job_id"], current_id);
    let after = status("status");
    assert_eq!(status("resume"), after);
    assert_eq!(after["ready_job_ids"], json!([current_id]));
    assert_eq!(after["blocked_job_ids"], json!([id]));
    assert_eq!(fs::read(jobs.join(format!("{id}.json"))).unwrap(), saved);
    let history = jobs.join(format!("{id}.attempts.json"));
    assert!(!history.exists());

    let request = serde_json::from_value(legacy).unwrap();
    let caps = support::read(cwd.join("caps.json"));
    let attempt =
        colorizer_ir::RenderAttempt::begin(&request, "attempt-0001".into(), 1, caps, &[]).unwrap();
    write(&history, &[attempt]);
    let receipt = fs::read(&history).unwrap();
    let active = status("resume");
    assert_eq!(
        active["reconcile_attempts"],
        json!([{"render_job_id":id,"attempt_id":"attempt-0001"}])
    );
    assert_eq!(active["blocked_job_ids"], json!([]));
    assert_eq!(fs::read(history).unwrap(), receipt);
}
