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
    RegionEvidence, RenderEvidence, RequiredRegion, build_render_evidence, layer_digest,
    mask_digest, scene_region_color, write_region_evidence, write_render_evidence,
};
pub use gate::publication_gate;
pub use ledger::{
    ReviewPass, load_ledger, record_review, review_entry, review_receipt, verify_review,
};
pub use pack::{ReviewItem, ReviewPack, build_review_pack};
pub use policy::{DefectPolicy, QaPolicy, QaThresholds, Threshold};
pub use qa::check_page;
