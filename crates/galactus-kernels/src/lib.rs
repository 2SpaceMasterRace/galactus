//! Pure kernels for the Galactus data pipeline.
//!
//! Python bindings, I/O, and execution runtimes live outside this crate.

#![forbid(unsafe_code)]
#![deny(clippy::cast_possible_truncation)]

mod bloom;
mod exact;

pub use bloom::{BLOCK_BYTES, BloomError, BloomFilter};
pub use exact::{ExactIndex, Observation};
