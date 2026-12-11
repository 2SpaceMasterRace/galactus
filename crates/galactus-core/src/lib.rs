//! Local, synchronous stages for the Galactus data pipeline.

#![forbid(unsafe_code)]

mod ingest;
mod output;

pub use ingest::{IngestOptions, IngestProgress, IngestStats, ingest, ingest_shards};
