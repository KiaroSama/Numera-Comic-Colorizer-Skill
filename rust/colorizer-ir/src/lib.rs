//! Shared contracts and durable project state.
#![forbid(unsafe_code)]

pub mod artifacts;
pub mod assignments;
pub mod batch;
pub mod cast;
pub mod context;
pub mod correspondence;
pub mod digest;
pub mod document;
pub mod error;
pub mod jobs;
pub mod journal;
pub mod masks;
pub mod material;
pub mod palette;
pub mod recovery;
pub mod references;
pub mod review;
pub mod runlog;
pub mod stages;
pub mod style;
pub mod workspace;

pub use artifacts::{
    with_artifact_transaction, with_host_attempt_transaction, with_mask_artifact_transaction,
};
pub use assignments::*;
pub use batch::*;
pub use context::*;
pub use correspondence::*;
pub use digest::*;
pub use document::*;
pub use error::*;
pub use jobs::*;
pub use journal::{commit_project, commit_project_with_lock, load_project, load_project_unlocked};
pub use masks::*;
pub use material::*;
pub use palette::*;
pub use recovery::*;
pub use references::*;
pub use review::*;
pub use runlog::*;
pub use stages::*;
pub use style::*;
pub use workspace::*;
