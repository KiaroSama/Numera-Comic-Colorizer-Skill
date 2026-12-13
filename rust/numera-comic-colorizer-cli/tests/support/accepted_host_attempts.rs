use super::{Flow, capabilities, prepare, read, saved_files, write};
use colorizer_ir::{JobState, RenderAttempt, Sha256Digest};
use serde_json::json;
use std::fs;

#[test]
fn accepted_local_pages_keep_outstanding_host_attempts_reconcilable() {
    for outcome in ["failed", "cancelled", "succeeded"] {
        let f = Flow::new(1);
        f.lock_palette(1);
        f.build_masks(1);
        capabilities(&f, "supported", Some(1));
        let job = prepare(&f).remove(0);
        let p = f.project_arg();
        let attempt = f.ok([
            "jobs",
            "begin-attempt",
            "--project",
            p,
            "--job",
            &job.render_job_id,
            "--capabilities",
            "capabilities.json",
        ]);
        let status = |outcome: &str| {
            let mut result = json!({
                "schema_version": 1,
                "render_job_id": job.render_job_id,
                "attempt_id": attempt["attempt_id"],
                "outcome": outcome,
            });
            if matches!(outcome, "partial" | "succeeded") {
                let page = &f.project().pages[0];
                let original = "candidates/alternate.png";
                image::RgbaImage::from_pixel(
                    page.width,
                    page.height,
                    image::Rgba([249, 255, 255, 255]),
                )
                .save(f.work.join(original))
                .unwrap();
                result["artifacts"] = json!([{
                    "relpath": original, "role": job.expected_role, "is_original": true,
                    "sha256": Sha256Digest::from_file(f.work.join(original)).unwrap()
                }]);
            }
            write(f.temp.path().join("result.json"), &result);
            f.ok(["jobs", "ingest", "--project", p, "--result", "result.json"])
        };
        assert_eq!(status("outcome_unknown")["kind"], "state_updated");
        f.compose();
        f.review();
        let before = f.project();
        let accepted = saved_files(&f.work.join("rendered"));
        let ledger = fs::read(f.work.join("review/ledger.json")).unwrap();
        let check = |pending: bool| {
            for command in ["status", "resume"] {
                let summary = f.ok([command, "--project", p]);
                let recovery = &summary["recovery"];
                let unresolved = if pending {
                    json!([{"render_job_id": job.render_job_id, "attempt_id": attempt["attempt_id"]}])
                } else {
                    json!([])
                };
                assert_eq!(recovery["reconcile_attempts"], unresolved);
                assert_eq!(recovery["ready_job_ids"], json!([]));
                assert_eq!(recovery["blocked_job_ids"], json!([]));
                assert_eq!(recovery["accepted_pages"], json!([job.page_id]));
            }
        };
        check(true);
        assert_eq!(status("pending")["kind"], "state_updated");
        if outcome == "succeeded" {
            assert_eq!(status("partial")["kind"], "candidate_ready");
            check(true);
            assert_eq!(status(outcome)["kind"], "candidate_ready");
        } else {
            assert_eq!(status(outcome)["kind"], "state_updated");
        }
        check(false);
        let history: Vec<RenderAttempt> = read(
            f.work
                .join(format!("jobs/{}.attempts.json", job.render_job_id)),
        );
        let expected = match outcome {
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Validated,
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].state, expected);
        assert_eq!(f.project(), before);
        assert_eq!(saved_files(&f.work.join("rendered")), accepted);
        assert_eq!(fs::read(f.work.join("review/ledger.json")).unwrap(), ledger);
        f.ok(["export", "--project", p, "--out", "local.cbz"]);
    }
}
