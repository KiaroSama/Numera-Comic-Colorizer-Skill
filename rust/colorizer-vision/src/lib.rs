//! Local source geometry, protection, and reference evidence.
#![forbid(unsafe_code)]

pub mod classify;
pub mod correspondence;
pub mod crops;
pub mod detect;
pub mod masks;
pub mod references;
pub mod regions;

pub use {
    classify::*, correspondence::*, crops::*, detect::*, masks::*, references::*, regions::*,
};
