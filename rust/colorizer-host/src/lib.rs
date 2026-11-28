//! Provider-neutral local job exchange.
#![forbid(unsafe_code)]
pub mod capabilities;
pub mod example_gen;
pub mod ingest;
pub mod jobs;
pub mod prompts;
mod store;
pub use {capabilities::*, example_gen::*, ingest::*, jobs::*, prompts::*};
