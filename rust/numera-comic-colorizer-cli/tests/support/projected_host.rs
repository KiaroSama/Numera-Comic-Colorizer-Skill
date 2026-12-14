use super::{Flow, compose, configured_flow, prepare, read, run, write};
use colorizer_ir::{ArtifactRole, MaskSet, RenderAttempt, RenderJobRequest, Sha256Digest};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::fs;

fn projection(f: &Flow) -> Value {
    let page = f.project().pages.remove(0);
    let dir = f.temp.path();
    let (w, h) = (page.width, page.height);
    let masks: MaskSet = read(f.work.join(format!("masks/{}.json", page.page_id)));
    RgbaImage::from_pixel(w, h, Rgba([252, 255, 255, 255]))
        .save(dir.join("host.png"))
        .unwrap();
    GrayImage::from_pixel(w, h, Luma([255]))
        .save(dir.join("art.png"))
        .unwrap();
    GrayImage::new(w, h).save(dir.join("guard.png")).unwrap();
    let input =
        |name: &str| json!({"path":name,"sha256":Sha256Digest::from_file(dir.join(name)).unwrap()});
    let p = [[0, 0], [w - 1, 0], [0, h - 1]];
    write(
        dir.join("guide.json"),
        &json!({"schema_version":1,"page_id":page.page_id,"source_sha256":page.canonical_sha256,"donor_page_id":page.page_id,"donor_source_sha256":page.canonical_sha256,"mask_sha256":masks.mask_sha256,"guide":input("host.png"),"art":input("art.png"),"target_guard":input("guard.png"),"donor_guard":input("guard.png"),"panels":[{"bounds":[0,0,w,h],"target":p,"donor":p,"guide":p}]}),
    );
    f.ok([
        "guide",
        "project",
        "--project",
        f.project_arg(),
        "--page",
        page.page_id.as_str(),
        "--donor-project",
        f.project_arg(),
        "--donor-page",
        page.page_id.as_str(),
        "--request",
        "guide.json",
    ])
}
fn envelope(f: &Flow, job: &RenderJobRequest, guide: &Value) -> Value {
    let attempt: RenderAttempt = serde_json::from_value(f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        f.project_arg(),
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ]))
    .unwrap();
    json!({"schema_version":1,"render_job_id":job.render_job_id,"attempt_id":attempt.attempt_id,"outcome":"succeeded","artifacts":[{"relpath":guide["candidate_relpath"],"sha256":guide["candidate_sha256"],"role":job.expected_role,"is_original":true}]})
}
fn submit(f: &Flow, result: &Value) -> Value {
    write(f.temp.path().join("projected-result.json"), result);
    f.ok([
        "jobs",
        "ingest",
        "--project",
        f.project_arg(),
        "--result",
        "projected-result.json",
    ])
}
fn remains_unrendered(f: &Flow) {
    let before = fs::read_dir(f.work.join("rendered")).unwrap().count();
    let status = run(
        f.temp.path(),
        [
            "compose",
            "--project",
            f.project_arg(),
            "--mode",
            "smooth-field",
            "--device",
            "cpu",
        ],
    );
    assert!(!status.status.success());
    assert_eq!(f.project().pages[0].rendered_rev, None);
    assert_eq!(
        fs::read_dir(f.work.join("rendered")).unwrap().count(),
        before
    );
}
#[test]
fn native_projected_candidates_validate_registration_and_receipts_before_rendering() {
    let f = configured_flow(1);
    let guide = projection(&f);
    let job = prepare(&f, "supported", "supported").remove(0);
    let mut result = envelope(&f, &job, &guide);
    let receipt = f
        .work
        .join(guide["candidate_relpath"].as_str().unwrap())
        .with_file_name("receipt.json");
    let original = fs::read(&receipt).unwrap();
    for (field, bad) in [
        ("donor_page_id", json!("p00002")),
        (
            "donor_source_sha256",
            json!(Sha256Digest::from_bytes(b"another source")),
        ),
        (
            "guide_sha256",
            json!(Sha256Digest::from_bytes(b"different proposal")),
        ),
        (
            "art_sha256",
            json!(Sha256Digest::from_bytes(b"different art")),
        ),
        (
            "target_guard_sha256",
            json!(Sha256Digest::from_bytes(b"different target guard")),
        ),
        (
            "donor_guard_sha256",
            json!(Sha256Digest::from_bytes(b"different donor guard")),
        ),
        ("candidate_relpath", json!("guides/other.png")),
        ("support_relpath", json!("guides/other.png")),
        ("width", json!(1)),
        ("registered_panels", json!(2)),
    ] {
        let mut modified = guide.clone();
        modified[field] = bad;
        write(&receipt, &modified);
        assert_eq!(submit(&f, &result)["kind"], "quarantined", "{field}");
    }
    fs::write(&receipt, &original).unwrap();
    let support = f.work.join(guide["support_relpath"].as_str().unwrap());
    let support_bytes = fs::read(&support).unwrap();
    for bytes in [
        mask_png_formats::subbyte_gray(&support_bytes, 4),
        mask_png_formats::animated(&support_bytes),
        support_bytes[..support_bytes.len() / 2].to_vec(),
    ] {
        fs::write(&support, &bytes).unwrap();
        let mut modified = guide.clone();
        modified["support_sha256"] = json!(Sha256Digest::from_bytes(&bytes));
        write(&receipt, &modified);
        assert_eq!(submit(&f, &result)["kind"], "quarantined");
    }
    fs::write(&support, &support_bytes).unwrap();
    fs::write(&receipt, &original).unwrap();
    let mut t = serde_json::to_value(&job.transform).unwrap();
    t["kind"] = json!("uniform_scale_pad");
    t["scale_x"] = json!(0.5);
    t["scale_y"] = json!(0.5);
    t["pad_left"] = json!(job.source_dims[0] / 4);
    t["pad_top"] = json!(job.source_dims[1] / 4);
    result["declared_transform"] = t;
    assert_eq!(submit(&f, &result)["kind"], "quarantined");
    let mut identity = serde_json::to_value(&job.transform).unwrap();
    identity["kind"] = json!("uniform_scale_pad");
    result["declared_transform"] = identity;
    let accepted = submit(&f, &result);
    assert_eq!(accepted["kind"], "candidate_ready");
    assert_eq!(
        accepted["data"]["guide_provenance"]["request_sha256"],
        guide["request_sha256"]
    );
    fs::remove_file(&support).unwrap();
    remains_unrendered(&f);
    fs::write(&support, b"changed projected support").unwrap();
    remains_unrendered(&f);
    fs::write(&support, &support_bytes).unwrap();
    let mut modified = guide.clone();
    modified["colored_pixels"] = json!(0);
    write(&receipt, &modified);
    remains_unrendered(&f);
    fs::remove_file(&receipt).unwrap();
    remains_unrendered(&f);
    fs::write(&receipt, &original).unwrap();
    let root = colorizer_ir::WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let active = f
        .work
        .join(format!("jobs/{}.candidate.json", job.render_job_id));
    let archived = f.work.join(format!(
        "jobs/{}.attempt-0001.candidate.json",
        job.render_job_id
    ));
    let archived_bytes = fs::read(&archived).unwrap();
    fs::remove_file(&archived).unwrap();
    remains_unrendered(&f);
    assert!(colorizer_host::verify_render_ingestion(&root, &f.project(), &job).is_err());
    fs::write(&archived, archived_bytes).unwrap();
    compose(&f);
    assert!(f.project().pages[0].rendered_rev.is_some());
    let active_bytes = fs::read(&active).unwrap();
    fs::remove_file(&active).unwrap();
    colorizer_host::verify_render_ingestion(&root, &f.project(), &job).unwrap();
    fs::write(active, active_bytes).unwrap();
}

#[path = "mask_png_formats.rs"]
mod mask_png_formats;
#[test]
fn palette_sheet_cannot_receive_an_already_projected_original() {
    let f = configured_flow(1);
    let guide = projection(&f);
    let job = prepare(&f, "unsupported", "unsupported").remove(0);
    assert_eq!(job.expected_role, ArtifactRole::PaletteSheet);
    let result = envelope(&f, &job, &guide);
    assert_eq!(submit(&f, &result)["kind"], "quarantined");
}
