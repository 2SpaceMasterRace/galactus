//! Standalone command-line entry point for Galactus.

#![forbid(unsafe_code)]

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, ensure};
use clap::{Parser, Subcommand};
use galactus_core::{IngestOptions, ingest, ingest_shards};
use indicatif::ProgressBar;

#[derive(Parser)]
#[command(
    name = "galactus",
    version,
    about = "Prepare reproducible training data.",
    after_help = "Example: galactus ingest shards/*.parquet runs/"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Ingest FineWeb Parquet shards into a new run.
    #[command(
        override_usage = "galactus ingest [OPTIONS] <INPUT>... <DESTINATION>",
        after_help = "Examples:\n  galactus ingest fineweb.parquet runs/\n  galactus ingest shards/*.parquet runs/"
    )]
    Ingest {
        /// Input Parquet files followed by the parent directory for the new run.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
        /// Name a new run directory directly instead of passing a destination parent.
        #[arg(long, value_name = "RUN", hide = true)]
        output: Option<PathBuf>,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = IngestOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Process at most this many rows across the inputs in order.
        #[arg(long)]
        limit: Option<usize>,
    },
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Ingest {
            mut paths,
            output,
            batch_rows,
            limit,
        } => {
            let bar = ProgressBar::new(0);
            let options = IngestOptions { batch_rows, limit };
            let on_progress = |progress: galactus_core::IngestProgress| {
                if bar.length() != Some(progress.rows_total) {
                    bar.set_length(progress.rows_total);
                }
                bar.set_position(progress.rows_written);
            };
            let result = match output {
                Some(output) => {
                    let [input] = paths.as_slice() else {
                        anyhow::bail!(
                            "--output takes exactly one input shard; use a positional destination for multiple shards"
                        );
                    };
                    ingest(input, &output, options, on_progress).map(|stats| (output, stats))
                }
                None => {
                    let destination = paths.pop().context("provide a destination directory")?;
                    ensure!(
                        !paths.is_empty(),
                        "provide at least one input shard followed by a destination directory"
                    );
                    ingest_shards(&paths, &destination, options, on_progress)
                }
            };
            bar.finish_and_clear();
            let (output, stats) = result?;
            println!(
                "{} documents · {} text bytes · {:.1} docs/s",
                stats.rows_written, stats.text_bytes, stats.rows_per_second
            );
            println!(
                "Parquet: {} bytes in {:.3}s · source setup: {:.3}s",
                stats.output_bytes, stats.ingest_seconds, stats.checksum_seconds
            );
            println!("Run: {}", output.display());
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("error: {error:#}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
