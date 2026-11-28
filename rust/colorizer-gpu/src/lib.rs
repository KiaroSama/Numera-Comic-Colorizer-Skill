//! Tiled GPU composition and CPU fallback.
#![forbid(unsafe_code)]
pub mod budget;
pub mod device;
pub mod kernels;
pub use {budget::*, device::*, kernels::*};
