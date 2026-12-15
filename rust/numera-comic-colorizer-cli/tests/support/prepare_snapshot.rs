use super::{Flow, capabilities, support};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn palette_can_advance_while_prepare_waits_for_an_external_observation() {
    let f = Flow::new(1);
    f.lock_palette(1);
    f.build_masks(1);
    capabilities(&f, "supported", Some(2));
    let dir = f.temp.path();
    let pipe = dir.join("observation.pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let project = f.project_arg();
    let open_timeout = Duration::from_secs(12);
    // The FIFO stays open across palette revise, masks inspect and masks revise.
    let prepare_timeout = open_timeout + support::COMMAND_TIMEOUT * 4;
    let output = thread::scope(|scope| {
        let prepare = scope.spawn(|| {
            support::run_with_timeout(
                dir,
                [
                    "jobs",
                    "prepare",
                    "--project",
                    project,
                    "--capabilities",
                    "observation.pipe",
                    "--mode",
                    "smooth-field",
                ],
                prepare_timeout,
            )
        });
        // A writer can open the pipe only after the CLI has reached the external observation.
        let (writer, ready) = mpsc::channel();
        let writer_path = &pipe;
        scope.spawn(move || {
            let _ = writer.send(OpenOptions::new().write(true).open(writer_path));
        });
        let mut observation = ready
            .recv_timeout(open_timeout)
            .unwrap_or_else(|error| {
                let _ = OpenOptions::new().read(true).write(true).open(&pipe);
                panic!("jobs prepare did not open its capability stream: {error}");
            })
            .unwrap();
        let revised = f.ok([
            "palette",
            "revise",
            "--project",
            project,
            "--character",
            "character-1",
            "--state",
            "default",
            "--swatch",
            "cloth.base=0099AA",
        ]);
        assert_eq!(revised["palette"]["revision"], 2);
        // Bring the reviewed manual binding forward with its approved swatch.
        f.resolve_masks(f.project().pages[0].page_id.as_str(), "character-1");
        observation
            .write_all(&fs::read(dir.join("capabilities.json")).unwrap())
            .unwrap();
        drop(observation);
        prepare.join().unwrap()
    });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let jobs: Vec<colorizer_ir::RenderJobRequest> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].palette_rev, 2);
    assert_eq!(jobs[0].region_mappings[0].srgb, [0, 153, 170]);
    let status = f.ok(["status", "--project", project]);
    assert_eq!(
        status["recovery"]["ready_job_ids"],
        serde_json::json!([jobs[0].render_job_id])
    );
}
