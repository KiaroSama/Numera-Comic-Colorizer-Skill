//! Machine QA and artifact-bound visual review.
#![forbid(unsafe_code)]

mod evidence;
mod files;
mod gate;
mod ledger;
mod pack;
mod policy;
mod qa;

pub use evidence::{
    RegionEvidence, RenderEvidence, RequiredRegion, build_render_evidence,
    build_render_evidence_with_mask_budget, layer_digest, mask_digest, scene_region_color,
    verify_render_evidence, write_region_evidence, write_render_evidence,
};
pub use gate::{PublicationApproval, publication_gate, publication_gate_with_lock};
pub use ledger::{
    ReviewPass, current_visual_findings_with_lock, load_ledger, record_review,
    record_review_with_lock, review_blockers_with_lock, review_entry, review_receipt,
    review_receipt_with_lock, validate_review_submission_with_lock, verify_review,
};
pub use pack::{ReviewItem, ReviewPack, build_review_pack};
pub use policy::{DefectPolicy, QaPolicy, QaThresholds, Threshold};
pub use qa::{QaUpdate, check_page, check_page_for_review, current_repair_report};
