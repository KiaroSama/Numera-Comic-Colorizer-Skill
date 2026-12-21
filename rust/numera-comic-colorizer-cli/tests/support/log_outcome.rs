use super::*;

#[test]
fn reg_log_outcome_matches_strict_exit_and_redacts_arguments() {
    let f = strict_repair_fixture();
    let p = f.project_arg();
    let args = ["qa", "check", "--project", p, "--policy", "strict.json"];
    let output = run(f.temp.path(), args);
    assert!(output.status.success());
    let normal: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(normal[0]["passed"], false);
    let output = run(
        f.temp.path(),
        [
            "qa",
            "check",
            "--project",
            p,
            "--policy",
            "strict.json",
            "--fail-on-defects",
        ],
    );
    assert!(!output.status.success());
    let strict: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(normal, strict);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("[WARNING] [cli] qa check: Strict report failed")
    );
    let masked = run(
        f.temp.path(),
        [
            "qa",
            "check",
            "--project",
            p,
            "--policy",
            "secret-fixture-file.json",
        ],
    );
    assert!(!masked.status.success());
    assert!(String::from_utf8_lossy(&masked.stderr).contains("[ERROR] [cli] qa check:"));
    let log = f.work.join("logs/run.log");
    let messages = fs::read_to_string(&log).unwrap();
    assert!(!messages.contains("secret-fixture-file.json") && !messages.contains("strict.json"));
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    let output = run(
        f.temp.path(),
        ["qa", "check", "--project", p, "--fail-on-defects"],
    );
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()[0]["passed"],
        true
    );
}
