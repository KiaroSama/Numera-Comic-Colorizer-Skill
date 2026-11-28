#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use std::fs;

use colorizer_ir::{RenderAttempt, RenderJobRequest, Sha256Digest};
use flow::{Flow, write};
use serde_json::json;
use support::run;

#[test]
fn partial_host_result_cannot_be_composed_or_published_before_success() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    let p = f.project_arg();
    write(
        f.temp.path().join("capabilities.json"),
        &json!({
            "schema_version": 1, "tool_identity": "offline.fixture",
            "observed_utc": "2026-01-01T00:00:00Z", "schema_evidence": "local fixture",
            "source_edit": "supported", "max_references": 4, "native_mask": "supported",
            "output_size_control": "supported", "original_retrieval": "supported",
            "seed_control": "unsupported", "async_jobs": "supported"
        }),
    );
    let jobs: Vec<RenderJobRequest> = serde_json::from_value(f.ok([
        "jobs",
        "prepare",
        "--project",
        p,
        "--capabilities",
        "capabilities.json",
        "--mode",
        "smooth-field",
    ]))
    .unwrap();
    let job = &jobs[0];
    let attempt: RenderAttempt = serde_json::from_value(f.ok([
        "jobs",
        "begin-attempt",
        "--project",
        p,
        "--job",
        &job.render_job_id,
        "--capabilities",
        "capabilities.json",
    ]))
    .unwrap();
    let project = f.project();
    let page = &project.pages[0];
    let candidate = "candidates/partial-original.png";
    fs::copy(
        f.work.join(page.canonical_relpath.as_str()),
        f.work.join(candidate),
    )
    .unwrap();
    let mut result = json!({
        "schema_version": 1, "render_job_id": job.render_job_id,
        "attempt_id": attempt.attempt_id, "outcome": "partial",
        "artifacts": [{"relpath": candidate, "role": job.expected_role,
            "sha256": Sha256Digest::from_file(f.work.join(candidate)).unwrap(),
            "is_original": true}]
    });
    let submit = |value: &serde_json::Value| {
        write(f.temp.path().join("result.json"), value);
        f.ok(["jobs", "ingest", "--project", p, "--result", "result.json"])
    };
    assert_eq!(submit(&result)["kind"], "candidate_ready");
    let compose = [
        "compose",
        "--project",
        p,
        "--device",
        "cpu",
        "--mode",
        "smooth-field",
    ];
    let output = run(f.temp.path(), compose);
    assert!(
        !output.status.success(),
        "partial result was composited: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(f.project(), project);
    assert!(
        !f.work
            .join(format!("rendered/{}.png", page.page_id))
            .exists()
    );
    let export = run(
        f.temp.path(),
        ["export", "--project", p, "--out", "partial.cbz"],
    );
    assert!(!export.status.success());
    assert!(!f.temp.path().join("partial.cbz").exists());

    result["outcome"] = json!("succeeded");
    assert_eq!(submit(&result)["kind"], "candidate_ready");
    f.ok(compose);
    f.review();
    assert_eq!(
        f.ok(["export", "--project", p, "--out", "complete.cbz"])["page_count"],
        2
    );
}
