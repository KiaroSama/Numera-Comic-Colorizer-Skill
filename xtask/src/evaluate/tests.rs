#[test]
fn reg_accept_paths() {
    super::paths_case().unwrap();
}

#[test]
fn reg_accept_render() {
    super::io_case().unwrap();
}

#[test]
fn reg_accept_exchange() -> Result<()> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()?;
    super::exchange_case(&workspace, false)?;
    super::exchange_case(&workspace, true)?;
    Ok(())
}

#[test]
fn reg_live_scope() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (root, job) = live_fixture(temp.path(), Exchange::Original)?;
    let mut project = colorizer_ir::load_project(&root)?;
    verify_host_page(&root, &project, &job)?;
    let path = root.path().join("color-bible.json");
    let mut palette: colorizer_ir::ColorBible = read_json(&path)?;
    palette.revision += 1;
    palette.characters.push(colorizer_ir::CharacterState {
        character_id: "other-character".into(),
        state_id: "other-state".into(),
        aliases: vec![],
        distinguishing_features: vec![],
        swatches: Default::default(),
        anchors: vec![],
    });
    palette.content_sha256 = Sha256Digest::from_bytes(&serde_json::to_vec(&(
        palette.revision,
        &palette.characters,
    ))?);
    save(&path, &palette)?;
    project.color_bible_rev = Some(palette.revision);
    verify_host_page(&root, &project, &job)?;
    let mut swapped = job.clone();
    swapped.render_job_id = "job-swapped".into();
    assert!(verify_host_page(&root, &project, &swapped).is_err());
    let previous = project.pages[0].mask_rev;
    project.pages[0].mask_rev = Some(9);
    assert!(verify_host_page(&root, &project, &job).is_err());
    project.pages[0].mask_rev = previous;
    let original = root.resolve(&project.pages[0].original_relpath)?;
    fs::write(original, b"changed source")?;
    assert!(verify_host_page(&root, &project, &job).is_err());
    Ok(())
}
#[test]
fn only_live_host_and_physical_gpu_may_remain_pending() {
    assert!(super::accepted_status("A01", "pass"));
    assert!(super::accepted_status("A22", "pending_live_host"));
    assert!(super::accepted_status("A27", "pending_hardware"));
    for (id, status) in [
        ("A01", "not_exercised"),
        ("A26", "pending_hardware"),
        ("A27", "fail"),
        ("A22", "pending_hardware"),
    ] {
        assert!(!super::accepted_status(id, status));
    }
}

use super::fixture::save;
use super::*;
use colorizer_ir::{CapabilitySupport, HostCapabilities, ValidatedCandidate};

enum Exchange {
    Local,
    Original,
    OriginalWithPendingTool,
}

fn live_fixture(base: &Path, exchange: Exchange) -> Result<(WorkRoot, RenderJobRequest)> {
    let host = !matches!(exchange, Exchange::Local);
    let staging = base.join("fixture");
    colorizer_host::generate_exchange_examples(&staging)?;
    let fixture = WorkRoot::open(&staging)?;
    let root = if host {
        fixture.clone()
    } else {
        WorkRoot::create(base.join("offline"))?
    };
    let mut project = colorizer_ir::load_project(&fixture)?;
    let job: RenderJobRequest = read_json(&staging.join("request.json"))?;
    let candidate = if host {
        let result = read_json(&staging.join("result.json"))?;
        let IngestOutcome::CandidateReady(candidate) =
            colorizer_host::ingest_result(&root, &result)?
        else {
            return Err("fixture ingestion failed".into());
        };
        Some(candidate)
    } else {
        project.revision = 0;
        let page = &project.pages[0];
        for path in [&page.original_relpath, &page.canonical_relpath] {
            fs::copy(fixture.resolve(path)?, root.resolve(path)?)?;
        }
        None
    };

    if matches!(exchange, Exchange::OriginalWithPendingTool) {
        // Only a request reserved before local approval may remain in flight.
        start_other_tool(&root, &project, &staging, &job)?;
    }
    let (project, evidence) =
        fixture::review_edited_page(&root, project, 0, &staging, candidate.as_ref(), None)?;
    let page = &project.pages[0];
    let spec = ExportSpec {
        format: ExportFormat::Cbz,
        quality: Default::default(),
        path: base.join("fixture.cbz"),
    };
    export_project(&project, &root, &spec)?;
    save(
        base.join("live.json"),
        &json!({
            "project_dir": if host { "fixture" } else { "offline" }, "package": "fixture.cbz",
            "artifacts": [{ "path": evidence.rendered_relpath, "sha256": evidence.rendered_sha256, "width": page.width, "height": page.height }]
        }),
    )?;
    Ok((root, job))
}

fn assert_live(base: &Path, expected: &str) -> Result<()> {
    let result = live(&base.join("live.json"));
    assert_eq!(live_case(String::new(), Some(&result)).0, expected);
    assert_eq!(result?.local_export, "pass");
    assert_eq!(
        verify_live(&base.join("live.json")).is_ok(),
        expected == "pass"
    );
    Ok(())
}

fn assert_publication_rejected(base: &Path) {
    let result = live(&base.join("live.json"));
    let error = result
        .as_ref()
        .err()
        .expect("invalid host provenance must block publication");
    assert!(
        matches!(
            error.downcast_ref::<colorizer_ir::ColorizerError>(),
            Some(colorizer_ir::ColorizerError::Conflict(reason))
                if reason.starts_with("publication blocked:") && reason.contains("page-1")
        ),
        "{error}"
    );
    assert_eq!(live_case(String::new(), Some(&result)).0, "fail");
}

#[test]
fn live_manifest_paths_must_stay_under_their_base_directory() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    live_fixture(base, Exchange::Local)?;
    let path = base.join("live.json");
    let valid: serde_json::Value = read_json(&path)?;
    let nested = base.join("evidence");
    fs::create_dir(&nested)?;
    let misplaced = nested.join("live.json");
    let mut bundle = valid.clone();
    bundle["project_dir"] = json!("../offline");
    bundle["package"] = json!("../fixture.cbz");
    save(&misplaced, &bundle)?;
    let result = live(&misplaced);
    let error = result.as_ref().err().expect("project path uses a parent");
    assert!(
        error
            .to_string()
            .contains("invalid relative path: ../offline")
    );

    bundle["project_dir"] = json!("offline");
    save(&path, &bundle)?;
    let result = live(&path);
    let error = result.as_ref().err().expect("package path uses a parent");
    assert!(
        error
            .to_string()
            .contains("invalid relative path: ../fixture.cbz")
    );

    save(&path, &valid)?;
    assert_live(base, "pending_live_host")
}

#[test]
fn local_export_without_host_jobs_does_not_pass_a22() -> Result<()> {
    let temp = tempfile::tempdir()?;
    live_fixture(temp.path(), Exchange::Local)?;
    let path = temp.path().join("live.json");
    let mut bundle: serde_json::Value = read_json(&path)?;
    bundle["project_dir"] = json!("offline/work");
    save(&path, &bundle)?;
    let result = live(&path);
    let error = result.as_ref().err().expect("work/ is inside the project");
    assert!(error.to_string().contains("project_dir"), "{error}");
    assert_eq!(live_case(String::new(), Some(&result)).0, "fail");
    bundle["project_dir"] = json!("offline");
    save(&path, &bundle)?;
    assert_live(temp.path(), "pending_live_host")
}

fn start_other_tool(
    root: &WorkRoot,
    project: &Project,
    staging: &Path,
    job: &RenderJobRequest,
) -> Result<()> {
    let mut tool_b: HostCapabilities = read_json(&root.path().join("host-capabilities.json"))?;
    tool_b.tool_identity = "tool B".into();
    tool_b.native_mask = CapabilitySupport::Supported;
    let later = colorizer_host::prepare_jobs(
        project,
        root,
        &tool_b,
        &read_json(&staging.join("palette.json"))?,
        &read_json(&staging.join("style.json"))?,
        job.mode,
    )?;
    let later = later.first().ok_or("missing alternate host job")?;
    assert_ne!(later.render_job_id, job.render_job_id);
    colorizer_host::begin_attempt(root, &later.render_job_id, &tool_b)?;
    Ok(())
}

#[test]
fn a22_keeps_passing_after_another_tool_starts() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (root, _) = live_fixture(temp.path(), Exchange::OriginalWithPendingTool)?;
    let caps: HostCapabilities = read_json(&root.path().join("host-capabilities.json"))?;
    assert_eq!(caps.tool_identity, "tool B");
    assert_live(temp.path(), "pass")
}

#[test]
fn a22_requires_current_successful_original_ingestion() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (root, job) = live_fixture(temp.path(), Exchange::Original)?;
    assert_live(temp.path(), "pass")?;
    let job_path = |suffix| {
        root.path()
            .join(format!("jobs/{}{suffix}.json", job.render_job_id))
    };
    let [request, attempt, active] = ["", ".attempts", ".candidate"].map(job_path);
    let candidate: ValidatedCandidate = read_json(&active)?;
    let receipt = job_path(&format!(".{}.candidate", candidate.attempt_id));
    fs::remove_file(&active)?;
    assert_live(temp.path(), "pass")?;
    let mut thumbnail = candidate.clone();
    thumbnail.artifact.is_original = false;
    save(&receipt, &thumbnail)?;
    assert_publication_rejected(temp.path());
    save(&receipt, &candidate)?;

    let history: Vec<colorizer_ir::RenderAttempt> = read_json(&attempt)?;
    let mut partial = history.clone();
    partial[0].events.pop();
    partial[0].state = JobState::ArtifactReceived;
    save(&attempt, &partial)?;
    assert_publication_rejected(temp.path());
    save(&attempt, &history)?;

    let bad = [
        (
            "source_sha256",
            json!(Sha256Digest::from_bytes(b"stale source")),
        ),
        ("page_id", json!("wrong-page")),
    ];
    for (key, value) in bad {
        let mut invalid = serde_json::to_value(&job)?;
        invalid[key] = value;
        save(&request, &invalid)?;
        assert_publication_rejected(temp.path());
    }
    Ok(())
}
