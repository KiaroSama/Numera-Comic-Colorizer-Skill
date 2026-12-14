use super::{Flow, capabilities, prepare, read, run, write};
use colorizer_ir::MaskSet;
use serde_json::{Value, json};
use std::fs;

#[test]
fn native_job_without_bindings_requires_current_workspace_inputs_before_spending_an_attempt() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported", Some(0));
    let job = prepare(&f).remove(0);
    assert!(job.references.is_empty() && job.region_mappings.is_empty());
    let id = job.render_job_id.as_str();
    let begin = [
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        id,
        "--capabilities",
        "capabilities.json",
    ];
    let history = f.work.join(format!("jobs/{id}.attempts.json"));
    let snapshot = f.work.join("host-capabilities.json");
    let mut prior: Value = read(f.temp.path().join("capabilities.json"));
    prior["tool_identity"] = json!("earlier.fixture");
    write(&snapshot, &prior);
    let before = fs::read(&snapshot).unwrap();
    let recovery = |cmd| f.ok([cmd, "--project", f.project_arg()])["recovery"].clone();
    let blocked = |case: &str| {
        let status = recovery("status");
        assert_eq!(status, recovery("resume"), "{case}");
        assert_eq!(status["ready_job_ids"], json!([]), "{case}");
        assert_eq!(status["blocked_job_ids"], json!([id]), "{case}");
        let reason = &status["blocked_job_reasons"][id];
        assert!(!reason.as_str().unwrap().trim().is_empty(), "{case}");
        let result = run(f.temp.path(), begin);
        assert!(!result.status.success(), "{case}");
        let error: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(reason, &error["message"], "{case}");
        assert!(!history.exists(), "{case}");
        assert_eq!(fs::read(&snapshot).unwrap(), before, "{case}");
    };

    let palette = f.work.join("color-bible.json");
    let style = f.work.join("style-lock.json");
    let scene = f.work.join("scene-context.json");
    let manifest = f.work.join(format!("masks/{}.json", job.page_id));
    let masks: MaskSet = read(&manifest);
    let editable = f.work.join(masks.e_relpath.as_str());
    let bindings = f.work.join(format!("masks/{}.regions.json", job.page_id));
    let census = f.work.join(format!("regions/{}.json", job.page_id));
    for path in [
        &palette, &style, &scene, &manifest, &editable, &bindings, &census,
    ] {
        let original = fs::read(path).unwrap();
        fs::remove_file(path).unwrap();
        blocked(&path.display().to_string());
        fs::write(path, original).unwrap();
    }

    for (file, key, value) in [
        (&census, "mask_rev", json!(masks.revision + 1)),
        (&census, "mask_sha256", json!("0".repeat(64))),
        (&census, "width", json!(masks.width + 1)),
        (&census, "regions", json!([])),
        (&bindings, "regions", json!([])),
    ] {
        let original = fs::read(file).unwrap();
        let mut changed: Value = read(file);
        changed[key] = value;
        write(file, &changed);
        blocked(key);
        fs::write(file, original).unwrap();
    }
    let original = fs::read(&bindings).unwrap();
    let mut changed: Value = read(&bindings);
    changed["regions"][0]["bounds"] = json!([0, 0, 1, 1]);
    write(&bindings, &changed);
    blocked("incorrect binding bounds");
    fs::write(&bindings, original).unwrap();

    let original = fs::read(&style).unwrap();
    let mut changed: Value = read(&style);
    changed["temperature_bias"] = json!(0.25);
    write(&style, &changed);
    blocked("stale style digest");
    fs::write(&style, original).unwrap();

    let original = fs::read(&scene).unwrap();
    write(
        &scene,
        &json!({"revision": job.scene_rev + 1, "overrides": []}),
    );
    blocked("stale scene revision");
    fs::write(&scene, original).unwrap();

    let original = fs::read(&editable).unwrap();
    fs::write(&editable, b"broken PNG").unwrap();
    blocked("unreadable editable plane");
    let mut plane = image::load_from_memory(&original).unwrap().into_luma8();
    plane[(0, 0)][0] ^= 255;
    plane.save(&editable).unwrap();
    blocked("changed editable pixels");
    fs::write(&editable, original).unwrap();

    let restored = recovery("resume");
    assert_eq!(restored["blocked_job_ids"], json!([]));
    assert_eq!(restored["ready_job_ids"], json!([id]));
    assert_eq!(f.ok(begin)["attempt_id"], "attempt-0001");
    fs::remove_file(&style).unwrap();
    let pending = recovery("resume");
    assert_eq!(pending["reconcile_attempts"][0]["render_job_id"], id);
    assert_eq!(pending["blocked_job_ids"], json!([]));
}

#[test]
fn locked_plans_and_job_preparation_leave_prior_work_intact_when_inputs_disappear() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported", Some(0));
    super::plan(&f);
    let job = prepare(&f).remove(0);
    let masks: MaskSet = read(f.work.join(format!("masks/{}.json", job.page_id)));
    let files = || super::saved_files(&f.work.join("jobs"));
    let before = files();
    let p = f.project_arg();
    let plan = [
        "plan",
        "--project",
        p,
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ];
    let prepare_jobs = [
        "jobs",
        "prepare",
        "--project",
        p,
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ];
    for path in [
        "scene-context.json",
        "style-lock.json",
        masks.e_relpath.as_str(),
        "regions/p00001.json",
        "source/p00001.png",
    ] {
        let path = f.work.join(path);
        let saved = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(!run(f.temp.path(), plan).status.success());
        assert!(!run(f.temp.path(), prepare_jobs).status.success());
        assert_eq!(files(), before);
        fs::write(path, saved).unwrap();
        super::plan(&f);
        assert_eq!(prepare(&f)[0].render_job_id, job.render_job_id);
    }
}
