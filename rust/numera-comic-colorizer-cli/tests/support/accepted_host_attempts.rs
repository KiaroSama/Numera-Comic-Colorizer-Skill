use super::{Flow, capabilities, prepare, read, run, saved_files, write};
use colorizer_ir::{JobState, RenderAttempt, Sha256Digest};
use serde_json::json;
use std::fs;

#[test]
fn accepted_local_pages_keep_outstanding_host_attempts_reconcilable() {
    for (outcome, initial, partial) in [
        ("failed", Some("submitted"), false),
        ("cancelled", None, false),
        ("succeeded", Some("outcome_unknown"), false),
        ("succeeded", Some("outcome_unknown"), true),
    ] {
        let f = Flow::new(1);
        f.lock_palette(1);
        f.build_masks(1);
        capabilities(&f, "supported", Some(1));
        let job = prepare(&f).remove(0);
        let p = f.project_arg();
        let begin = [
            "jobs",
            "begin-attempt",
            "--project",
            p,
            "--job",
            &job.render_job_id,
            "--capabilities",
            "capabilities.json",
        ];
        let attempt = f.ok(begin);
        let status = |outcome: &str, conflict: bool| {
            let mut result = json!({
                "schema_version": 1,
                "render_job_id": job.render_job_id,
                "attempt_id": attempt["attempt_id"],
                "outcome": outcome,
            });
            if matches!(outcome, "partial" | "succeeded") {
                let page = &f.project().pages[0];
                let original = if conflict {
                    "candidates/conflict.png"
                } else {
                    "candidates/alternate.png"
                };
                image::RgbaImage::from_pixel(
                    page.width,
                    page.height,
                    image::Rgba([if conflict { 62 } else { 249 }, 255, 255, 255]),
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
        if let Some(state) = initial {
            assert_eq!(status(state, false)["kind"], "state_updated");
        }
        f.compose();
        f.review();
        let before = f.project();
        let accepted = saved_files(&f.work.join("rendered"));
        let layers = saved_files(&f.work.join("layers"));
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
                assert_eq!(
                    recovery["accepted_pages"],
                    json!(
                        before
                            .pages
                            .iter()
                            .map(|page| &page.page_id)
                            .collect::<Vec<_>>()
                    )
                );
                assert_eq!(recovery["unaccepted_pages"], json!([]));
            }
        };
        check(true);
        assert_eq!(status("pending", false)["kind"], "state_updated");
        check(true);
        if partial {
            assert_eq!(status("partial", false)["kind"], "candidate_ready");
            check(true);
        }
        let kind = if outcome == "succeeded" {
            "candidate_ready"
        } else {
            "state_updated"
        };
        assert_eq!(status(outcome, false)["kind"], kind);
        let history_file = f
            .work
            .join(format!("jobs/{}.attempts.json", job.render_job_id));
        let terminal = fs::read(&history_file).unwrap();
        assert_eq!(status(outcome, false)["kind"], kind);
        assert_eq!(status("succeeded", true)["kind"], "quarantined");
        let snapshot = f.work.join("host-capabilities.json");
        let observed = fs::read(&snapshot).unwrap();
        assert!(!run(f.temp.path(), begin).status.success());
        assert_eq!(fs::read(snapshot).unwrap(), observed);
        assert_eq!(fs::read(&history_file).unwrap(), terminal);
        check(false);
        let history: Vec<RenderAttempt> = read(history_file);
        let expected = match outcome {
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Validated,
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].state, expected);
        assert_eq!(f.project(), before);
        assert_eq!(saved_files(&f.work.join("rendered")), accepted);
        assert_eq!(saved_files(&f.work.join("layers")), layers);
        assert_eq!(fs::read(f.work.join("review/ledger.json")).unwrap(), ledger);
        f.ok(["export", "--project", p, "--out", "local.cbz"]);
        if outcome != "succeeded" {
            f.ok([
                "repair",
                "reopen",
                "--project",
                p,
                "--page",
                job.page_id.as_str(),
            ]);
            assert_eq!(f.ok(begin)["attempt_id"], "attempt-0002");
        }
    }
}
