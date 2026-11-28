#[path = "support/flow.rs"]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{RenderAttempt, RenderJobRequest, Sha256Digest};
use flow::{Flow, write};
use serde_json::json;

#[test]
fn offline_jobs_quarantine_bad_results_and_complete_review() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    let caps = "fixture capabilities.json";
    write(
        f.temp.path().join(caps),
        &json!({
            "schema_version":1,"tool_identity":"offline.fixture","model_identity":null,
            "observed_utc":"2026-01-01T00:00:00Z","schema_evidence":"fixture PNG exchange",
            "source_edit":"supported","max_references":4,"native_mask":"supported",
            "output_size_control":"supported","original_retrieval":"supported",
            "seed_control":"unsupported","async_jobs":"unsupported"
        }),
    );
    let p = f.project_arg();
    let plan = f.ok([
        "plan",
        "--project",
        p,
        "--capabilities",
        caps,
        "--mode",
        "smooth-field",
    ]);
    assert_eq!(plan["mode"], "smooth_field");
    assert_eq!(plan["route"], "source_edit_native_mask");
    let jobs: Vec<RenderJobRequest> = serde_json::from_value(f.ok([
        "jobs",
        "prepare",
        "--project",
        p,
        "--capabilities",
        caps,
        "--mode",
        "smooth-field",
    ]))
    .unwrap();
    assert_eq!(jobs.len(), 2);
    let job = &jobs[0];
    let attempt: RenderAttempt = serde_json::from_value(f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        p,
        "--job",
        &job.render_job_id,
        "--capabilities",
        caps,
    ]))
    .unwrap();
    assert_eq!(attempt.render_job_id, job.render_job_id);
    assert_eq!(
        serde_json::to_value(&attempt).unwrap()["events"][0]["kind"],
        "submission_intent"
    );
    let staged = "candidates/local.png";
    let src = f
        .project()
        .pages
        .into_iter()
        .find(|p| p.page_id == job.page_id)
        .unwrap();
    fs::copy(
        f.work.join(src.canonical_relpath.as_str()),
        f.work.join(staged),
    )
    .unwrap();
    let digest = Sha256Digest::from_file(f.work.join(staged)).unwrap();
    let result = json!({"schema_version":1,"render_job_id":job.render_job_id,"attempt_id":attempt.attempt_id,
        "outcome":"succeeded","artifacts":[{"relpath":staged,"role":job.expected_role,
        "width":src.width,"height":src.height,"format":"png","sha256":digest,"is_original":true}]});
    let submit = |body: &serde_json::Value| {
        write(f.temp.path().join("result.json"), body);
        f.ok(["jobs", "ingest", "--project", p, "--result", "result.json"])
    };
    let mut wrong = result.clone();
    wrong["render_job_id"] = json!(jobs[1].render_job_id);
    assert_eq!(submit(&wrong)["kind"], "quarantined");
    for (field, bad) in [
        ("sha256", json!(Sha256Digest::from_bytes(b"wrong bytes"))),
        ("width", json!(src.width + 1)),
        ("height", json!(src.height + 1)),
    ] {
        let mut wrong = result.clone();
        wrong["artifacts"][0][field] = bad;
        let response = submit(&wrong);
        assert_eq!(response["kind"], "quarantined", "{field}: {response}");
    }
    let bytes = fs::read(f.work.join(staged)).unwrap();
    fs::write(f.work.join(staged), b"corrupt fixture PNG").unwrap();
    assert_eq!(submit(&result)["kind"], "quarantined");
    fs::write(f.work.join(staged), bytes).unwrap();
    let accepted = submit(&result);
    assert_eq!(accepted["kind"], "candidate_ready");
    assert_eq!(accepted["data"]["sha256"], json!(digest));
    assert_eq!(
        Sha256Digest::from_file(
            f.work
                .join(accepted["data"]["artifact"]["relpath"].as_str().unwrap())
        )
        .unwrap(),
        digest
    );
    let composed = f.compose();
    assert_eq!(composed.as_array().unwrap().len(), 2);
    assert!(
        composed
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["protected_changed_pixels"] == 0)
    );
    f.review();
}
