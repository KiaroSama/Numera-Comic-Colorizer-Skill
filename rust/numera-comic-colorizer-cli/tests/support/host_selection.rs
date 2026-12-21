//! Check page-level selection without mutating the job ledger.
use super::*;

#[test]
fn reg_explicit_choice_ignores_oversized_peer() {
    let f = unbound();
    let first = prepare(&f).remove(0);
    submit_original(&f, &first);
    let mut caps: Value = read(f.temp.path().join("caps.json"));
    caps["native_mask"] = json!("unsupported");
    write(f.temp.path().join("caps.json"), &caps);
    let second = prepare(&f).remove(0);
    assert_ne!(first.render_job_id, second.render_job_id);
    let response = begin(&f, &second);
    assert!(response.status.success());
    let attempt: colorizer_ir::RenderAttempt = serde_json::from_slice(&response.stdout).unwrap();
    let relative = "candidates/other-review.png";
    let file = f.work.join(relative);
    image::RgbaImage::from_pixel(
        second.source_dims[0],
        second.source_dims[1],
        image::Rgba([251, 255, 255, 255]),
    )
    .save(&file)
    .unwrap();
    write(
        f.temp.path().join("accepted.json"),
        &json!({
            "schema_version":1, "render_job_id":second.render_job_id, "attempt_id":attempt.attempt_id,
            "outcome":"succeeded", "artifacts":[{"role":second.expected_role, "relpath":relative,
                "is_original":true, "sha256":Sha256Digest::from_file(&file).unwrap()}]
        }),
    );
    assert_eq!(
        f.ok([
            "jobs",
            "ingest",
            "--project",
            f.project_arg(),
            "--result",
            "accepted.json"
        ])["kind"],
        "candidate_ready"
    );
    let choose = |id: &str| {
        run(
            f.temp.path(),
            [
                "compose",
                "--project",
                f.project_arg(),
                "--mode",
                "smooth-field",
                "--device",
                "cpu",
                "--budget-mib",
                "4",
                "--job",
                id,
            ],
        )
    };
    for (large, small) in [(&first, &second), (&second, &first)] {
        let candidate: colorizer_ir::ValidatedCandidate = read(
            f.work
                .join(format!("jobs/{}.candidate.json", large.render_job_id)),
        );
        let path = f.work.join(candidate.artifact.relpath.as_str());
        let original = fs::read(&path).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(4 << 20)
            .unwrap();
        let output = choose(&small.render_job_id);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let proof: Value = read(
            f.work
                .join(format!("rendered/{}.evidence.json", small.page_id)),
        );
        assert_eq!(proof["source_render_job_id"], small.render_job_id);
        assert!(!choose(&large.render_job_id).status.success());
        fs::write(path, original).unwrap();
    }
}

fn assert_rejection(output: Output, code: &str, reason: &str) {
    assert!(!output.status.success());
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["ok"], false);
    assert_eq!(error["code"], code);
    assert!(
        error["message"].as_str().unwrap().contains(reason),
        "{error}"
    );
}

#[test]
fn automatic_selection_identifies_the_unreadable_job_and_preserves_the_render() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    submit_original(&f, &job);
    let id = &job.render_job_id;
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    f.ok(args);
    let jobs = f.work.join("jobs");
    let rendered = f.work.join("rendered");
    let original = saved_files(&jobs);
    let before = saved_files(&rendered);
    for suffix in [
        "json",
        "attempts.json",
        "candidate.json",
        "attempt-0001.candidate.json",
    ] {
        let record = jobs.join(format!("{id}.{suffix}"));
        let bytes = fs::read(&record).unwrap();
        fs::write(&record, b"{").unwrap();
        let damaged = saved_files(&jobs);
        let reason = format!("render job {id}: JSON:");
        assert_rejection(run(f.temp.path(), args), "VALIDATION", &reason);
        if matches!(suffix, "json" | "attempts.json") {
            assert_rejection(
                run(f.temp.path(), ["status", "--project", f.project_arg()]),
                "VALIDATION",
                &reason,
            );
        }
        assert_eq!(saved_files(&jobs), damaged);
        assert_eq!(saved_files(&rendered), before);
        fs::write(&record, bytes).unwrap();
    }

    // Retain unrecorded files outside the project while the original requests recover.
    let isolated = f.temp.path().join("isolated");
    fs::create_dir(&isolated).unwrap();
    for name in ["private draft", "job-private-draft"] {
        let stray = jobs.join(format!("{name}.json"));
        let kept = isolated.join(format!("{name}.json"));
        fs::write(&stray, b"{").unwrap();
        let bad = run(f.temp.path(), args);
        assert!(!String::from_utf8_lossy(&bad.stdout).contains(name));
        assert_rejection(bad, "VALIDATION", "JSON:");
        assert_eq!(fs::read(&stray).unwrap(), b"{");
        fs::rename(stray, &kept).unwrap();
        assert_eq!(fs::read(&kept).unwrap(), b"{");
    }
    assert_eq!(saved_files(&rendered), before);
    f.ok(args);
    let proof: Value = read(rendered.join(format!("{}.evidence.json", job.page_id)));
    assert_eq!(proof["source_render_job_id"], job.render_job_id);
    assert_eq!(saved_files(&jobs), original);
}

#[test]
fn request_schema_and_reader_agree_on_required_fields_and_reject_stray_objects() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    let schema: Value =
        serde_json::from_str(include_str!("../../../../schemas/render-job.schema.json")).unwrap();
    let request = serde_json::to_value(&job).unwrap();
    assert_eq!(
        serde_json::from_value::<RenderJobRequest>(request.clone()).unwrap(),
        job
    );
    let required = schema["required"].as_array().unwrap();
    let properties = schema["properties"].as_object().unwrap();
    for field in required {
        let name = field.as_str().unwrap();
        assert!(properties.contains_key(name), "{name}");
        assert!(request.get(name).is_some(), "{name}");
    }
    for name in request.as_object().unwrap().keys() {
        assert!(properties.contains_key(name), "{name}");
    }
    for name in properties.keys() {
        let mut omitted = request.clone();
        omitted.as_object_mut().unwrap().remove(name);
        let decoded = serde_json::from_value::<RenderJobRequest>(omitted);
        assert_eq!(
            decoded.is_err(),
            required.iter().any(|field| field == name.as_str()),
            "{name}"
        );
    }

    submit_original(&f, &job);
    let compose = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    f.ok(compose);
    let jobs = f.work.join("jobs");
    let rendered = f.work.join("rendered");
    let before = saved_files(&rendered);
    let original = saved_files(&jobs);
    let mut missing = request.clone();
    missing.as_object_mut().unwrap().remove("prompt_text");
    let mut wrong_type = request;
    wrong_type["mask_rev"] = json!([]);
    for (name, data) in [
        ("draft", json!({})),
        ("incomplete", missing),
        ("wrong-type", wrong_type),
    ] {
        let file = jobs.join(format!("{name}.json"));
        write(&file, &data);
        let bytes = fs::read(&file).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), data);
        assert!(serde_json::from_slice::<RenderJobRequest>(&bytes).is_err());
        let damaged = saved_files(&jobs);
        let result = run(f.temp.path(), compose);
        assert!(!String::from_utf8_lossy(&result.stdout).contains(name));
        assert_rejection(result, "VALIDATION", "JSON:");
        assert_eq!(saved_files(&jobs), damaged);
        assert_eq!(saved_files(&rendered), before);
        let kept = f.temp.path().join(format!("{name}.json"));
        fs::rename(file, &kept).unwrap();
        assert_eq!(fs::read(kept).unwrap(), bytes);
    }
    f.ok(["status", "--project", f.project_arg()]);
    f.ok(compose);
    assert_eq!(saved_files(&jobs), original);
}

#[test]
fn misplaced_request_reports_only_the_managed_filename_id_and_recovers() {
    let f = unbound();
    let job = prepare(&f).remove(0);
    submit_original(&f, &job);
    let compose = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    f.ok(compose);
    let jobs = f.work.join("jobs");
    let rendered = f.work.join("rendered");
    let before = saved_files(&rendered);
    let original = saved_files(&jobs);
    let id = &job.render_job_id;
    let path = jobs.join(format!("{id}.json"));
    let saved = fs::read(&path).unwrap();
    let mut misplaced = job.clone();
    misplaced.render_job_id = format!("job-{}", Sha256Digest::from_bytes(b"other request"));
    write(&path, &misplaced);
    let damaged = saved_files(&jobs);
    for output in [
        run(f.temp.path(), compose),
        run(f.temp.path(), ["status", "--project", f.project_arg()]),
    ] {
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains(misplaced.render_job_id.as_str())
        );
        assert_rejection(
            output,
            "VALIDATION",
            &format!("render job {id}: request filename differs"),
        );
    }
    assert_eq!(saved_files(&jobs), damaged);
    assert_eq!(saved_files(&rendered), before);
    fs::write(&path, saved).unwrap();

    // An unrecorded copy has no managed filename ID. Neither ID can be trusted here.
    let alias = jobs.join("unrecorded-copy.json");
    write(&alias, &job);
    let error = run(f.temp.path(), compose);
    let message = String::from_utf8_lossy(&error.stdout);
    assert!(!message.contains("unrecorded-copy"));
    assert!(!message.contains(id.as_str()));
    assert_rejection(error, "VALIDATION", "request filename differs");
    let isolated = f.temp.path().join("unrecorded-copy.json");
    let bytes = fs::read(&alias).unwrap();
    fs::rename(alias, &isolated).unwrap();
    assert_eq!(fs::read(isolated).unwrap(), bytes);
    assert_eq!(saved_files(&rendered), before);
    f.ok(["status", "--project", f.project_arg()]);
    f.ok(compose);
    assert_eq!(saved_files(&jobs), original);
}

#[test]
fn repeated_choices_select_one_verified_job_per_page_in_any_order() {
    let f = Flow::new(2);
    f.lock_palette(2);
    f.build_masks(2);
    capabilities(&f, "supported");
    let jobs = prepare(&f);
    assert_eq!(jobs.len(), 2);
    assert_ne!(jobs[0].page_id, jobs[1].page_id);
    for job in &jobs {
        submit_original(&f, job);
    }
    let before = saved_files(&f.work.join("jobs"));
    f.ok([
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
        "--job",
        &jobs[1].render_job_id,
        "--job",
        &jobs[0].render_job_id,
    ]);
    for job in &jobs {
        let proof: Value = read(
            f.work
                .join(format!("rendered/{}.evidence.json", job.page_id)),
        );
        assert_eq!(proof["source_render_job_id"], job.render_job_id);
    }
    assert_eq!(before, saved_files(&f.work.join("jobs")));
}

#[test]
fn complete_corrected_colors_precede_legacy_results_without_breaking_ties() {
    let f = unbound();
    let legacy = legacy_empty_request(&f);
    let caps = read(f.temp.path().join("caps.json"));
    let attempt =
        colorizer_ir::RenderAttempt::begin(&legacy, "attempt-0001".into(), 1, caps, &[]).unwrap();
    let history = f
        .work
        .join(format!("jobs/{}.attempts.json", legacy.render_job_id));
    write(&history, &[&attempt]);
    submit_result(&f, &legacy, &attempt);
    let saved = fs::read(&history).unwrap();
    let current = prepare(&f).remove(0);
    submit_original(&f, &current);
    let args = [
        "compose",
        "--project",
        f.project_arg(),
        "--mode",
        "smooth-field",
        "--device",
        "cpu",
    ];
    f.ok(args);
    let proof = f
        .work
        .join(format!("rendered/{}.evidence.json", legacy.page_id));
    let rendered: Value = read(&proof);
    assert_eq!(rendered["source_render_job_id"], current.render_job_id);
    assert_eq!(saved, fs::read(&history).unwrap());

    let archive = |job: &RenderJobRequest| {
        f.work.join(format!(
            "jobs/{}.attempt-0001.candidate.json",
            job.render_job_id
        ))
    };
    let attempts = f
        .work
        .join(format!("jobs/{}.attempts.json", current.render_job_id));
    let saved_attempts = fs::read(&attempts).unwrap();
    let complete_receipt = fs::read(archive(&current)).unwrap();
    let legacy_receipt = fs::read(archive(&legacy)).unwrap();
    let choose = |id: &str| {
        run(
            f.temp.path(),
            [
                "compose",
                "--project",
                f.project_arg(),
                "--mode",
                "smooth-field",
                "--device",
                "cpu",
                "--job",
                id,
            ],
        )
    };
    let current_json = format!("render job {}: JSON:", current.render_job_id);
    let legacy_json = format!("render job {}: JSON:", legacy.render_job_id);
    for broken in [&attempts, &archive(&current)] {
        let saved = fs::read(broken).unwrap();
        let previous: Value = read(&proof);
        fs::write(broken, b"{").unwrap();
        assert_rejection(choose(&current.render_job_id), "VALIDATION", &current_json);
        assert_eq!(read::<Value>(&proof), previous);
        f.ok(args);
        assert_eq!(
            read::<Value>(&proof)["source_render_job_id"],
            legacy.render_job_id
        );
        assert!(choose(&legacy.render_job_id).status.success());
        assert_eq!(fs::read(broken).unwrap(), b"{");
        fs::write(broken, saved).unwrap();
        f.ok(args);
        assert_eq!(
            read::<Value>(&proof)["source_render_job_id"],
            current.render_job_id
        );
    }
    assert_eq!(saved_attempts, fs::read(&attempts).unwrap());
    fs::write(archive(&current), b"{").unwrap();
    f.ok(args);
    let fallback: Value = read(&proof);
    let previous_render = saved_files(&f.work.join("rendered"));
    assert_eq!(fallback["source_render_job_id"], legacy.render_job_id);
    fs::write(archive(&legacy), b"{").unwrap();
    assert_rejection(choose(&legacy.render_job_id), "VALIDATION", &legacy_json);
    assert_rejection(run(f.temp.path(), args), "VALIDATION", &current_json);
    assert_eq!(read::<Value>(&proof), fallback);

    // A different failure on the older job must survive the first job's parse error.
    fs::write(archive(&legacy), &complete_receipt).unwrap();
    let damaged = saved_files(&f.work.join("jobs"));
    assert_rejection(
        choose(&legacy.render_job_id),
        "CONFLICT",
        &format!(
            "render job {}: host candidate receipts disagree",
            legacy.render_job_id
        ),
    );
    assert_rejection(run(f.temp.path(), args), "VALIDATION", &current_json);
    assert_eq!(damaged, saved_files(&f.work.join("jobs")));
    assert_eq!(read::<Value>(&proof), fallback);
    assert_eq!(previous_render, saved_files(&f.work.join("rendered")));

    // A verified complete result rules out the earlier job before its archive is read.
    fs::write(archive(&current), complete_receipt).unwrap();
    fs::write(archive(&legacy), b"{").unwrap();
    assert_rejection(
        choose(&legacy.render_job_id),
        "VALIDATION",
        "selected job is ineligible",
    );
    assert_eq!(read::<Value>(&proof), fallback);
    assert_eq!(previous_render, saved_files(&f.work.join("rendered")));
    assert_eq!(fs::read(archive(&legacy)).unwrap(), b"{");
    fs::write(archive(&legacy), legacy_receipt).unwrap();
    assert_rejection(
        choose(&legacy.render_job_id),
        "VALIDATION",
        "selected job is ineligible",
    );
    assert_eq!(read::<Value>(&proof), fallback);

    let mut other: Value = read(f.temp.path().join("caps.json"));
    other["native_mask"] = json!("unsupported");
    write(f.temp.path().join("caps.json"), &other);
    let peer = prepare(&f).remove(0);
    assert_ne!(peer.render_job_id, current.render_job_id);
    submit_original(&f, &peer);
    let conflict = run(f.temp.path(), args);
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stdout).contains("multiple current verified candidates")
    );
    let message = String::from_utf8_lossy(&conflict.stdout);
    assert!(message.contains(&current.render_job_id));
    assert!(message.contains(&peer.render_job_id));
    let before = saved_files(&f.work.join("jobs"));
    assert!(!choose("job-missing").status.success());
    assert!(!choose(&legacy.render_job_id).status.success());
    let duplicate = run(
        f.temp.path(),
        [
            "compose",
            "--project",
            f.project_arg(),
            "--mode",
            "smooth-field",
            "--device",
            "cpu",
            "--job",
            &peer.render_job_id,
            "--job",
            &current.render_job_id,
        ],
    );
    assert!(!duplicate.status.success());
    let wrong_mode = run(
        f.temp.path(),
        [
            "compose",
            "--project",
            f.project_arg(),
            "--mode",
            "region-flat",
            "--job",
            &peer.render_job_id,
        ],
    );
    assert!(!wrong_mode.status.success());
    assert_eq!(read::<Value>(&proof), fallback);
    for id in [&peer.render_job_id, &current.render_job_id] {
        assert!(choose(id).status.success());
        assert_eq!(read::<Value>(&proof)["source_render_job_id"], id.as_str());
    }
    assert_eq!(before, saved_files(&f.work.join("jobs")));
    assert_eq!(saved, fs::read(&history).unwrap());
}
