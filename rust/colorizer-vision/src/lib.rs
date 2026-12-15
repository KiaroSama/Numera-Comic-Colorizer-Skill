//! Local source geometry, protection, and reference evidence.
#![forbid(unsafe_code)]

mod artwork;
pub use artwork::{ReviewedArtworkInput, decode_gray_plane, decode_guide_mask};
pub mod classify;
pub mod correspondence;
pub mod crops;
pub mod detect;
pub mod detections;
pub mod flatting;
pub mod masks;
pub mod references;
pub mod regions;
pub mod still;

pub use {
    classify::*,
    correspondence::*,
    crops::*,
    detect::*,
    detections::*,
    flatting::*,
    masks::{
        MaskBuffers, MaskRevisionOptions, ProtectionPolicy, apply_label_revision,
        apply_mask_revision, apply_mask_revision_with_options, build_masks,
        build_masks_retaining_uncertainty, has_confirmed_or_manual_protection,
        load_auto_protection, protection_reviewed, render_mask_overlay_png, validate_masks,
    },
    references::*,
    regions::*,
};
