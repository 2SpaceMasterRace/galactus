//! Pure kernels for the Galactus data pipeline.
//!
//! Python bindings, I/O, and execution runtimes live outside this crate.

#![forbid(unsafe_code)]
#![deny(clippy::cast_possible_truncation)]

mod bloom;
mod decon;
mod exact;
mod lines;
mod minhash;
pub mod pack;
pub mod quality;

pub use bloom::{BLOCK_BYTES, BloomError, BloomFilter};
pub use decon::{IndexFull, Match, NgramIndex, Words};
pub use exact::{ExactIndex, Observation};
pub use lines::{Cut, cut_lines, lines};
pub use minhash::{MinHash, UnionFind, jaccard, normalize};
