//! Provider-neutral local job exchange.
#![forbid(unsafe_code)]
pub mod capabilities;
mod current_regions;
pub mod example_gen;
mod guide;
pub mod ingest;
pub mod jobs;
pub mod prompts;
mod store;
pub use jobs::{begin_attempt, prepare_jobs, prepare_jobs_with_target_size, select_palette_route};
pub use {capabilities::*, example_gen::*, ingest::*, prompts::*};
