use crate::{Result, eval_cases::check};
use colorizer_ir::*;

pub(super) fn run(case: u32) -> Option<Result<String>> {
    Some(match case {
        30 | 31 => ledger(case),
        _ => return None,
    })
}

fn ledger(case: u32) -> Result<String> {
    let digest = Sha256Digest::from_bytes(b"review fixture");
    let entry = ReviewEntry {
        run_id: "review-fixture".into(),
        page_id: PageId::new("page-1")?,
        item_id: "page".into(),
        stage: 5,
        artifact_rev: 1,
        source_sha256: digest.clone(),
        mask_sha256: digest.clone(),
        region_map_sha256: digest.clone(),
        context_sha256: digest.clone(),
        layer_sha256: digest.clone(),
        rendered_sha256: digest.clone(),
        review_pack_sha256: digest,
        reviewer_role: StageRole::Stage5aAdversarialReviewer,
        review_mode: ReviewMode::SequentialRolePass,
        worker_id: None,
        verdict: ReviewVerdict::Pass,
        defects: vec![],
        recorded_utc: "2026-01-01T00:00:00Z".into(),
    };
    let ledger = |entries| ReviewLedger {
        schema_version: SCHEMA_VERSION,
        run_id: entry.run_id.clone(),
        entries,
    };
    let expected = std::slice::from_ref(&entry);
    if case == 30 {
        let old = ledger(vec![entry.clone()]);
        let mut fresh = entry.clone();
        fresh.artifact_rev = 2;
        let expected = std::slice::from_ref(&fresh);
        check(
            old.verify(expected).is_err() && ledger(vec![fresh.clone()]).verify(expected).is_ok(),
            "A changed artifact revision rejects the old pass and accepts a fresh Stage 5a pass.",
        )
    } else {
        let mut repair = entry.clone();
        repair.reviewer_role = StageRole::Stage5bDefectRepair;
        check(
            ledger(vec![]).verify(expected).is_err()
                && ledger(vec![entry.clone(), entry.clone()])
                    .verify(expected)
                    .is_err()
                && ledger(vec![repair]).verify(expected).is_err()
                && ledger(vec![entry.clone()]).verify(expected).is_ok(),
            "Missing, duplicate, and repair-role entries fail; a declared sequential Stage 5a pass verifies.",
        )
    }
}
