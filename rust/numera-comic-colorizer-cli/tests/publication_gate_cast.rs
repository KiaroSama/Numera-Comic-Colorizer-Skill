#[path = "support/flow.rs"]
#[allow(dead_code)]
mod flow;
mod support;

use colorizer_ir::WorkRoot;
use colorizer_review::{publication_gate, publication_gate_with_lock};
use flow::{Flow, write};
use serde_json::{Value, json};
use std::fs;

fn manage_cast(f: &Flow) {
    write(
        f.temp.path().join("roster.json"),
        &json!({
            "schema_version": 1,
            "appearances": [],
            "non_cast_props": [{"character_id": "lantern", "state_id": "brass"}]
        }),
    );
    let status = f.ok([
        "cast",
        "scope",
        "--project",
        f.project_arg(),
        "--roster",
        "roster.json",
    ]);
    assert_eq!(status["status"], "pending");
}

fn record_decision(f: &Flow, decision: &str) {
    let packet = f.ok(["cast", "approval-packet", "--project", f.project_arg()]);
    write(
        f.temp.path().join("cast-decision.json"),
        &json!({
            "schema_version": 1,
            "packet_sha256": packet["packet_sha256"],
            "human_id": "fixture-reader",
            "decision": decision,
            "evidence": format!("The fixture reader explicitly selected {decision}.")
        }),
    );
    f.ok([
        "cast",
        "human-approve",
        "--project",
        f.project_arg(),
        "--receipt",
        "cast-decision.json",
    ]);
}

fn assert_gate_agrees_with_blocked_export(f: &Flow, expected: &str) {
    let response = support::run(
        f.temp.path(),
        [
            "export",
            "--project",
            f.project_arg(),
            "--out",
            "blocked.cbz",
        ],
    );
    assert!(!response.status.success());
    let diagnostic: Value = serde_json::from_slice(&response.stdout).unwrap();
    assert!(
        diagnostic["message"].as_str().unwrap().contains(expected),
        "{diagnostic}"
    );
    assert!(!f.temp.path().join("blocked.cbz").exists());

    let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
    let project = f.project();
    let gate = publication_gate(&project, &root).unwrap();
    let lock = root.lock().unwrap();
    let retained = publication_gate_with_lock(&project, &root, &lock).unwrap();
    assert!(
        !gate.allowed && !retained.allowed,
        "Both public publication gates must reject the same cast state as export: {gate:?}; {retained:?}"
    );
    for report in [gate, retained] {
        assert!(
            report
                .blockers
                .iter()
                .any(|message| message.contains(expected)),
            "{report:?}"
        );
    }
}

#[test]
fn publication_gates_reject_pending_cast_approval() {
    let f = Flow::new(0);
    f.review();
    manage_cast(&f);
    assert_gate_agrees_with_blocked_export(&f, "human cast approval is pending or rejected");
}

#[test]
fn publication_gates_reject_a_rejected_cast_packet() {
    let f = Flow::new(0);
    f.review();
    manage_cast(&f);
    record_decision(&f, "accept");
    record_decision(&f, "reject");
    assert_gate_agrees_with_blocked_export(&f, "human cast approval is pending or rejected");
}

#[test]
fn publication_gates_reject_a_missing_managed_cast_registry() {
    let f = Flow::new(0);
    f.review();
    manage_cast(&f);
    record_decision(&f, "accept");
    let registry = f.work.join("references/cast/registry.json");
    fs::rename(&registry, registry.with_extension("saved.json")).unwrap();
    assert_gate_agrees_with_blocked_export(&f, "managed cast registry");
}

#[test]
fn reg_cast_receipt_rejects_damaged_current_approval() {
    let f = Flow::new(0);
    f.review();
    manage_cast(&f);
    record_decision(&f, "accept");
    let registry = f.work.join("references/cast/registry.json");
    let original = fs::read(&registry).unwrap();
    for (field, value) in [
        ("schema_version", json!(9999)),
        ("human_id", json!(" ")),
        ("evidence", json!("")),
    ] {
        let mut data: Value = serde_json::from_slice(&original).unwrap();
        data["decisions"][0]["receipt"][field] = value;
        write(&registry, &data);
        for args in [
            ["cast", "status", "--project", f.project_arg()],
            ["compose", "--device=cpu", "--project", f.project_arg()],
        ] {
            assert!(
                !support::run(f.temp.path(), args).status.success(),
                "{field}"
            );
        }
        assert_gate_agrees_with_blocked_export(
            &f,
            if field == "schema_version" {
                "schema"
            } else {
                "identity"
            },
        );
    }
    fs::write(registry, original).unwrap();
    assert_eq!(
        f.ok(["cast", "status", "--project", f.project_arg()])["status"],
        "accepted"
    );
    assert_eq!(
        f.ok([
            "export",
            "--project",
            f.project_arg(),
            "--out",
            "approved.cbz"
        ])["page_count"],
        1
    );
}

#[test]
fn publication_gates_allow_legacy_and_currently_approved_cast_projects() {
    let f = Flow::new(0);
    f.review();
    for managed in [false, true] {
        if managed {
            manage_cast(&f);
            record_decision(&f, "accept");
        }
        let root = WorkRoot::open(f.temp.path().join(f.project_arg())).unwrap();
        let project = f.project();
        assert!(publication_gate(&project, &root).unwrap().allowed);
        {
            let lock = root.lock().unwrap();
            assert!(
                publication_gate_with_lock(&project, &root, &lock)
                    .unwrap()
                    .allowed
            );
        }
        let out = if managed {
            "approved.cbz"
        } else {
            "legacy.cbz"
        };
        let report = f.ok(["export", "--project", f.project_arg(), "--out", out]);
        assert_eq!(report["page_count"], 1);
        assert_eq!(report["lossless_verified"], true);
    }
}

#[test]
fn private_proof_never_counts_as_an_approved_delivery() {
    let f = Flow::new(0);
    let project = f.project_arg();
    let args = |name| ["private-proof", "--project", project, "--out", name];
    let out = "rough.proof.pdf";
    assert!(!support::run(f.temp.path(), args(out)).status.success());
    manage_cast(&f);
    assert!(!support::run(f.temp.path(), args(out)).status.success());
    record_decision(&f, "accept");
    let manifest = f.work.join("project.json");
    let before = std::fs::read(&manifest).unwrap();
    let report = f.ok(args(out));
    assert_eq!(report["preview"], true);
    assert_eq!(report["lossless_verified"], false);
    assert_eq!(report["page_count"], 1);
    let proof = f.temp.path().join(out);
    let bytes = std::fs::read(&proof).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    assert_eq!(
        report["proof_sha256"],
        serde_json::to_value(colorizer_ir::Sha256Digest::from_bytes(&bytes)).unwrap()
    );
    for name in [out, "final.pdf", "Story 色/work/hidden.proof.pdf"] {
        assert!(!support::run(f.temp.path(), args(name)).status.success());
    }
    assert_eq!(std::fs::read(&proof).unwrap(), bytes);
    assert_eq!(std::fs::read(manifest).unwrap(), before);
    f.review();
    let verify = |name| ["qa", "package", "--project", project, "--package", name];
    std::fs::copy(proof, f.temp.path().join("renamed.pdf")).unwrap();
    assert!(
        !support::run(f.temp.path(), verify("renamed.pdf"))
            .status
            .success()
    );
    f.ok(["export", "--project", project, "--out", "final.pdf"]);
    assert_eq!(f.ok(verify("final.pdf"))["lossless_verified"], true);
}
