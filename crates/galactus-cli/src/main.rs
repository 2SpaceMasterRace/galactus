//! Standalone command-line entry point for Galactus.

#![forbid(unsafe_code)]

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, ensure};
use clap::builder::Styles;
use clap::builder::styling::AnsiColor;
use clap::{Parser, Subcommand};
use galactus_core::{
    BloomOptions, BloomProgress, BloomScope, ExactOptions, ExactProgress, IngestOptions,
    bloom_dedup, exact_dedup, ingest, ingest_shards,
};

mod terminal;

#[derive(Parser)]
#[command(
    name = "galactus",
    version,
    about = "Prepare reproducible training data.",
    styles = Styles::styled()
        .header(AnsiColor::Cyan.on_default().bold())
        .usage(AnsiColor::Cyan.on_default().bold())
        .literal(AnsiColor::Green.on_default().bold())
        .placeholder(AnsiColor::Cyan.on_default())
        .error(AnsiColor::Red.on_default().bold()),
    after_help = "Example: galactus ingest shards/*.parquet runs/"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Ingest FineWeb Parquet or Common Crawl WET/WARC files into a new run.
    #[command(
        override_usage = "galactus ingest [OPTIONS] <INPUT>... <DESTINATION>",
        after_help = "The format comes from the extension: .parquet (FineWeb), .warc.wet.gz (text) or .warc.gz (raw HTTP responses). One format per run.\n\nExamples:\n  galactus ingest fineweb.parquet runs/\n  galactus ingest CC-MAIN-*.warc.wet.gz runs/"
    )]
    Ingest {
        /// Input files followed by the parent directory for the new run.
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
    /// Remove duplicates from a completed Galactus run.
    Dedup {
        #[command(subcommand)]
        method: Dedup,
    },
}

#[derive(Subcommand)]
enum Dedup {
    /// Keep the first document for each byte-identical text.
    Exact {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = ExactOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Maximum number of distinct texts held in the index.
        #[arg(long, default_value_t = ExactOptions::default().max_entries)]
        max_entries: NonZeroUsize,
    },
    /// Drop or edit probable repeats with a fixed-size Bloom filter.
    #[command(
        after_help = "Examples:\n  galactus dedup bloom runs/run-abc runs/ --field paragraph\n  galactus dedup bloom runs/run-abc runs/ --filter-mib 16 --count-false-positives"
    )]
    Bloom {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// What counts as one key: document, url or paragraph.
        #[arg(long, default_value_t = BloomOptions::default().scope)]
        field: BloomScope,
        /// Filter size in MiB. About 11 bits per distinct key gives 1% false positives.
        #[arg(long, default_value_t = BloomOptions::default().filter_bytes.get() >> 20)]
        filter_mib: usize,
        /// Count false positives against an exact set of keys (uses more memory).
        #[arg(long)]
        count_false_positives: bool,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = BloomOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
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
            let bar = terminal::progress("Ingest");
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
            terminal::ingest(&output, &stats).context("write ingest summary")?;
            Ok(())
        }
        Command::Dedup {
            method:
                Dedup::Exact {
                    input,
                    destination,
                    batch_rows,
                    max_entries,
                },
        } => {
            let bar = terminal::progress("Exact dedup");
            let result = exact_dedup(
                &input,
                &destination,
                ExactOptions {
                    batch_rows,
                    max_entries,
                },
                |progress: ExactProgress| {
                    if bar.length() != Some(progress.rows_total) {
                        bar.set_length(progress.rows_total);
                    }
                    bar.set_position(progress.rows_read);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::exact(&output, &stats).context("write exact dedup summary")?;
            Ok(())
        }
        Command::Dedup {
            method:
                Dedup::Bloom {
                    input,
                    destination,
                    field,
                    filter_mib,
                    count_false_positives,
                    batch_rows,
                },
        } => {
            let filter_bytes = filter_mib
                .checked_mul(1 << 20)
                .and_then(NonZeroUsize::new)
                .context("--filter-mib must be at least 1 and fit in memory addresses")?;
            let bar = terminal::progress("Bloom dedup");
            let result = bloom_dedup(
                &input,
                &destination,
                BloomOptions {
                    batch_rows,
                    scope: field,
                    filter_bytes,
                    audit: count_false_positives,
                },
                |progress: BloomProgress| {
                    if bar.length() != Some(progress.rows_total) {
                        bar.set_length(progress.rows_total);
                    }
                    bar.set_position(progress.rows_read);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::bloom(&output, &stats).context("write Bloom dedup summary")?;
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    if let Err(error) = run(Cli::parse()) {
        terminal::error(&error);
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
