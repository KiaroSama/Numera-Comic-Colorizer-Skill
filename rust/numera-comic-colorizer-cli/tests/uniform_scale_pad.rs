#[path = "support/flow.rs"]
pub mod flow;
mod support;

use colorizer_ir::{MaskSet, RenderAttempt, RenderJobRequest, Sha256Digest, TransformKind};
use flow::{Flow, write};
use image::{Rgb, RgbImage, Rgba, RgbaImage};
use serde_json::{Value, json};
use support::{chapter, ok, read, run};

const SOURCE: (u32, u32) = (96, 64);
const TARGET: (u32, u32) = (79, 53);

#[test]
fn smooth_field_registers_the_requested_target_size() {
    register_scaled_candidate(false);
}

#[test]
fn smooth_field_registers_the_result_transform_for_an_identity_job() {
    register_scaled_candidate(true);
}

fn register_scaled_candidate(declare_in_result: bool) {
    let (temp, input) = chapter().unwrap();
    let mut source = RgbaImage::from_pixel(SOURCE.0, SOURCE.1, Rgba([240, 240, 240, 255]));
    for x in 0..SOURCE.0 {
        source.put_pixel(x, 0, Rgba([0, 0, 0, 255]));
    }
    source.save(input.join("page_1.png")).unwrap();
    RgbImage::from_pixel(32, 24, Rgb([226, 51, 115]))
        .save(input.join("page_2.png"))
        .unwrap();
    ok(
        temp.path(),
        ["import", input.to_str().unwrap(), "--out", "Story 色"],
    );
    let f = Flow {
        work: temp.path().join("Story 色/work"),
        temp,
    };
    let p = f.project_arg();
    let project = f.project();
    let page = &project.pages[0];
    let id = page.page_id.as_str();
    f.ok(["masks", "build", "--project", p, "--page", id]);
    f.lock_palette(1);
    f.resolve_masks(id, "character-1");

    let caps = "fixture capabilities.json";
    write(
        f.temp.path().join(caps),
        &json!({
            "schema_version": 1, "tool_identity": "offline.fixture",
            "observed_utc": "2026-01-01T00:00:00Z", "schema_evidence": "fixture PNG exchange",
            "source_edit": "supported", "max_references": 4, "native_mask": "supported",
            "output_size_control": "supported", "original_retrieval": "supported",
            "seed_control": "unsupported", "async_jobs": "unsupported"
        }),
    );
    let prepare = [
        "jobs",
        "prepare",
        "--project",
        p,
        "--capabilities",
        caps,
        "--mode",
        "smooth-field",
    ];
    let with_size = |size| {
        let [jobs, action, project, p, caps_flag, caps, mode_flag, mode] = prepare;
        [
            jobs,
            action,
            project,
            p,
            caps_flag,
            caps,
            mode_flag,
            mode,
            "--target-size",
            size,
        ]
    };
    let jobs: Vec<RenderJobRequest> = serde_json::from_value(if declare_in_result {
        f.ok(prepare)
    } else {
        for invalid in ["0x53", "79x", "79xx53", "+79x53", "-79x53"] {
            let output = run(f.temp.path(), with_size(invalid));
            assert!(!output.status.success(), "accepted {invalid}");
            let error: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(error["code"], "VALIDATION", "{error}");
            assert!(error["message"].as_str().unwrap().contains("WIDTHxHEIGHT"));
        }
        f.ok(with_size("79X53"))
    })
    .unwrap();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job.crop_rect, [0, 0, SOURCE.0, SOURCE.1]);
    assert_eq!(
        (
            job.transform.kind,
            (job.transform.dst_width, job.transform.dst_height)
        ),
        if declare_in_result {
            (TransformKind::Identity, SOURCE)
        } else {
            (TransformKind::UniformScalePad, TARGET)
        }
    );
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
    let staged = "candidates/scaled.png";
    RgbImage::from_pixel(TARGET.0, TARGET.1, Rgb([100, 180, 70]))
        .save(f.work.join(staged))
        .unwrap();
    let mut result = json!({
        "schema_version": 1, "render_job_id": job.render_job_id, "attempt_id": attempt.attempt_id,
        "outcome": "succeeded", "artifacts": [{
            "relpath": staged, "role": job.expected_role, "is_original": true,
            "width": TARGET.0, "height": TARGET.1, "format": "png",
            "sha256": Sha256Digest::from_file(f.work.join(staged)).unwrap()
        }]
    });
    if declare_in_result {
        result["declared_transform"] = json!({
            "kind": "uniform_scale_pad", "src_width": SOURCE.0, "src_height": SOURCE.1,
            "dst_width": TARGET.0, "dst_height": TARGET.1, "pad_left": 0, "pad_top": 0,
            "scale_x": f64::from(TARGET.0) / f64::from(SOURCE.0),
            "scale_y": f64::from(TARGET.1) / f64::from(SOURCE.1)
        });
    }
    write(f.temp.path().join("result.json"), &result);
    let receipt = f.ok(["jobs", "ingest", "--project", p, "--result", "result.json"]);
    assert_eq!(receipt["kind"], "candidate_ready", "{receipt}");
    let composed = f.ok([
        "compose",
        "--project",
        p,
        "--device",
        "cpu",
        "--mode",
        "smooth-field",
    ]);
    assert_eq!(composed.as_array().unwrap().len(), 1);
    assert_eq!(composed[0]["protected_changed_pixels"], 0);
    let rendered = image::open(f.work.join(format!("rendered/{}.png", page.page_id)))
        .unwrap()
        .into_rgba8();
    assert_eq!(rendered.dimensions(), SOURCE);

    let masks: MaskSet = read(f.work.join(format!("masks/{}.json", page.page_id)));
    let protected = image::open(f.work.join(masks.p_relpath.as_str()))
        .unwrap()
        .into_luma8();
    assert!(protected.pixels().any(|pixel| pixel[0] != 0));
    for (x, y, _) in protected
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel[0] != 0)
    {
        assert_eq!(rendered.get_pixel(x, y), source.get_pixel(x, y));
    }
}
