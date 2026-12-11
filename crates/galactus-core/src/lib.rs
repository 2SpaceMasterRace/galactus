//! Local, synchronous stages for the Galactus data pipeline.

#![forbid(unsafe_code)]

mod bloom;
mod document_run;
mod exact;
mod filter_stage;
mod ingest;
mod output;
mod warc;

pub use bloom::{BloomOptions, BloomProgress, BloomScope, BloomStats, bloom_dedup};
pub use exact::{ExactOptions, ExactProgress, ExactStats, exact_dedup};
pub use ingest::{IngestOptions, IngestProgress, IngestStats, ingest, ingest_shards};
