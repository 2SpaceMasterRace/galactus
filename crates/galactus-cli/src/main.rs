//! Standalone command-line entry point for Galactus.

#![forbid(unsafe_code)]

use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, ensure};
use clap::builder::Styles;
use clap::builder::styling::AnsiColor;
use clap::{ArgGroup, Parser, Subcommand, ValueEnum};

use terminal::ACCENT_ANSI;

use galactus_core::{
    Benchmark, BloomOptions, BloomProgress, DecontaminateOptions, DecontaminateProgress,
    ExactOptions, ExactProgress, IngestOptions, LineageOptions, LineagePhase, LineageProgress,
    LinesOptions, LinesProgress, MinhashOptions, MinhashPhase, MinhashProgress, PackOptions,
    PackPhase, PackProgress, PackStrategy, QualityOptions, QualityProgress, QualitySelection, Rule,
    TokenizeOptions, TokenizePhase, TokenizeProgress, TraceOptions, TraceTarget, UrlOptions,
    UrlProgress, bloom_dedup, decontaminate, exact_dedup, ingest, ingest_shards, line_dedup,
    lineage, minhash_dedup, pack, quality_filter, tokenize, trace, url_dedup,
};

mod terminal;
mod update;

#[derive(Parser)]
#[command(
    name = "galactus",
    version,
    about = "Prepare reproducible training data.",
    styles = Styles::styled()
        .header(ACCENT_ANSI.on_default().bold())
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
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
        /// Process at most this many rows across the inputs in order.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Remove duplicates from a completed Galactus run.
    Dedup {
        #[command(subcommand)]
        method: Dedup,
    },
    /// Drop documents that contain evaluation benchmark text.
    #[command(
        after_help = "A document is contaminated when it shares an n-gram of normalized words (digits kept, at least one letter) with a benchmark record: question then correct answer. Benchmark files are pinned by SHA-256; fetch them with scripts/fetch-benchmarks.\n\nExamples:\n  galactus decontaminate runs/run-abc runs/\n  galactus decontaminate runs/run-abc runs/ --benchmarks mmlu --ngram 8 --keep-contaminated"
    )]
    Decontaminate {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Comma-separated benchmarks to match against.
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            default_value = "mmlu,gsm8k,hellaswag"
        )]
        benchmarks: Vec<BenchmarkArg>,
        /// Directory holding <benchmark>/<split>.parquet.
        #[arg(long, default_value = DecontaminateOptions::DEFAULT_BENCHMARK_DIR)]
        benchmark_dir: PathBuf,
        /// Words per n-gram.
        #[arg(long, default_value_t = DecontaminateOptions::default().ngram)]
        ngram: NonZeroUsize,
        /// Tag contaminated documents but keep them.
        #[arg(long)]
        keep_contaminated: bool,
        /// Most benchmark n-grams to index, about 24 bytes each.
        #[arg(long, default_value_t = DecontaminateOptions::default().max_ngrams)]
        max_ngrams: NonZeroUsize,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = DecontaminateOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Update the galactus binary to the latest release.
    Update {
        /// Only report whether an update is available.
        #[arg(long)]
        check: bool,
    },
    /// Train a byte-level BPE tokenizer on a sample of a run, then encode every document.
    #[command(
        after_help = "Uses Hugging Face tokenizers with Llama 3's pre-tokenizer (GPT-4 split regex, numbers in runs of 1–3 digits) and one special token, <|endoftext|>, which encoding never adds. The sample and the held-out set are chosen by xxh3 of doc_id, so they do not depend on input order.\n\nExamples:\n  galactus tokenize runs/run-abc runs/\n  galactus tokenize runs/run-abc runs/ --tokenizer data/demo/r4/gpt2-tokenizer.json"
    )]
    Tokenize {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Vocabulary size, special token included.
        #[arg(long, default_value_t = TokenizeOptions::default().vocab_size, conflicts_with = "tokenizer")]
        vocab_size: NonZeroUsize,
        /// Most text to train on, sampled by doc_id hash.
        #[arg(long, default_value_t = TokenizeOptions::default().sample_bytes.get() >> 20, conflicts_with = "tokenizer")]
        sample_mib: u64,
        /// Documents kept out of training and measured for tokens per byte.
        #[arg(long, value_name = "FRACTION", default_value_t = TokenizeOptions::default().held_out)]
        held_out: f64,
        /// Encode with this tokenizer.json; skip training.
        #[arg(long, value_name = "PATH")]
        tokenizer: Option<PathBuf>,
        /// Worker threads [default: all cores]. Output does not depend on it.
        #[arg(long)]
        threads: Option<NonZeroUsize>,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = TokenizeOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Pack encoded documents into fixed-length training sequences.
    #[command(
        after_help = "A document longer than seq-len is cut from its start into seq-len chunks, each a sequence of its own; the remainder packs like any document. best-fit reads in input order, puts each document in the fullest open sequence it fits, and when K are open emits the fullest one. bfd and ffd sort all documents first and hold every token in memory (Ding et al. 2024). chunk concatenates and cuts every seq-len tokens.\n\nExamples:\n  galactus pack runs/run-abc runs/\n  galactus pack runs/run-abc runs/ --seq-len 8192 --open-sequences 64"
    )]
    Pack {
        /// A completed `galactus tokenize` run (tokenizer.json, tokens.parquet).
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Tokens per sequence.
        #[arg(long, value_name = "TOKENS", default_value_t = PackOptions::default().seq_len)]
        seq_len: NonZeroU32,
        /// Most partly filled sequences held at once; about K × seq-len × 4 bytes.
        #[arg(long, value_name = "K", default_value_t = PackOptions::default().open_sequences)]
        open_sequences: NonZeroUsize,
        /// Packer.
        #[arg(long, value_enum, default_value = "best-fit")]
        strategy: StrategyArg,
        /// Appended to every document, inside its span.
        #[arg(long, value_name = "TOKEN", default_value_t = PackOptions::default().eos)]
        eos: String,
        /// Fills the tail of a sequence; never inside cu_seqlens.
        #[arg(long, value_name = "TOKEN", default_value_t = PackOptions::default().pad)]
        pad: String,
        /// Seeds the shuffle of finished sequences.
        #[arg(long, default_value_t = PackOptions::default().seed)]
        seed: u64,
        /// Memory for shuffle buckets before they spill to disk.
        #[arg(long, value_name = "MIB", default_value_t = PackOptions::default().memory_bytes.get() >> 20)]
        memory_mib: u64,
        /// Worker threads [default: all cores]. Output does not depend on it.
        #[arg(long)]
        threads: Option<NonZeroUsize>,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = PackOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Merge a run chain's decisions, tokens and spans into one lineage table.
    #[command(
        after_help = "Follows each manifest's input from a pack run back to ingest and checks every file's SHA-256 against the chain. Fails if any ingested document does not end in exactly one state (dropped by one stage, or packed with every token in one span), or any valid token is not in exactly one span.\n\nExamples:\n  galactus lineage runs/run-pack runs/"
    )]
    Lineage {
        /// A completed `galactus pack` run.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = LineageOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Trace a packed sequence, or a document, back to its source record.
    #[command(
        group(ArgGroup::new("target").required(true).args(["sequence_id", "doc"])),
        after_help = "A sequence shows its spans, each document's per-stage decisions and its source record. A document shows its decisions and the sequences that hold its tokens: the ones to rebuild if it is deleted.\n\nExamples:\n  galactus trace runs/run-lineage 40210\n  galactus trace runs/run-lineage --doc sha256:6930…:17 --source"
    )]
    Trace {
        /// A completed `galactus lineage` run.
        lineage: PathBuf,
        /// The sequence to trace.
        sequence_id: Option<u64>,
        /// Trace this document instead.
        #[arg(long, value_name = "DOC_ID")]
        doc: Option<String>,
        /// Also read each document's source record at its stored offset.
        #[arg(long)]
        source: bool,
        /// Bytes of text shown per span.
        #[arg(long, value_name = "BYTES", default_value_t = TraceOptions::default().preview_bytes)]
        preview: usize,
        /// Print JSON on stdout.
        #[arg(long)]
        json: bool,
    },
    /// Inspect the local result cache.
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// Keep documents that pass an explicitly selected set of quality rules.
    #[command(
        group(ArgGroup::new("selection").required(true).args(["recipe", "rules"])),
        after_help = "Examples:\n  galactus filter runs/run-abc runs/ --recipe fineweb-quality-v1\n  galactus filter runs/run-abc runs/ --rules dup-line-frac-v1 --audit"
    )]
    Filter {
        /// A completed Galactus text run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Select an English web recipe.
        #[arg(long, value_enum)]
        recipe: Option<QualityRecipe>,
        /// Run only these comma-separated versioned rule IDs, in order.
        #[arg(long, value_delimiter = ',', value_name = "RULE_ID")]
        rules: Vec<Rule>,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = QualityOptions::DEFAULT_BATCH_ROWS)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
        /// Write all rule scores, including after the first rejection.
        #[arg(long)]
        audit: bool,
    },
}

#[derive(Subcommand)]
enum CacheCommand {
    /// List cached runs, oldest used first.
    List,
    /// Evict least-used entries until the cache fits in the size budget.
    Prune {
        /// Evict until at most this many MiB remain.
        #[arg(long)]
        max_mib: usize,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum BenchmarkArg {
    /// MMLU dev, validation and test.
    Mmlu,
    /// GSM8K test.
    Gsm8k,
    /// HellaSwag validation.
    Hellaswag,
}

impl From<BenchmarkArg> for Benchmark {
    fn from(arg: BenchmarkArg) -> Self {
        match arg {
            BenchmarkArg::Mmlu => Self::Mmlu,
            BenchmarkArg::Gsm8k => Self::Gsm8k,
            BenchmarkArg::Hellaswag => Self::Hellaswag,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum StrategyArg {
    /// Online best fit in input order with at most K open sequences.
    BestFit,
    /// Best-Fit-Decreasing over every document (holds every token).
    Bfd,
    /// First-Fit-Decreasing over every document (holds every token).
    Ffd,
    /// Concatenate and cut every seq-len tokens.
    Chunk,
}

impl From<StrategyArg> for PackStrategy {
    fn from(arg: StrategyArg) -> Self {
        match arg {
            StrategyArg::BestFit => Self::BestFit,
            StrategyArg::Bfd => Self::Bfd,
            StrategyArg::Ffd => Self::Ffd,
            StrategyArg::Chunk => Self::Chunk,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum QualityRecipe {
    /// Gopher quality and repetition.
    GopherV1,
    /// Gopher repetition and quality, then the FineWeb document rules.
    FinewebQualityV1,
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
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
        /// Maximum number of distinct texts held in the index.
        #[arg(long, default_value_t = ExactOptions::default().max_entries)]
        max_entries: NonZeroUsize,
    },
    /// Drop documents whose exact text a fixed-size Bloom filter has probably seen.
    #[command(
        after_help = "Examples:\n  galactus dedup bloom runs/run-abc runs/\n  galactus dedup bloom runs/run-abc runs/ --filter-mib 16 --count-false-positives"
    )]
    Bloom {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Filter size in MiB. About 11 bits per distinct document gives 1% false positives.
        #[arg(long, default_value_t = BloomOptions::default().filter_bytes.get() >> 20)]
        filter_mib: usize,
        /// Count false positives against an exact set of text hashes (uses more memory).
        #[arg(long)]
        count_false_positives: bool,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = BloomOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Drop near-duplicate documents: MinHash LSH, then exact Jaccard inside each cluster.
    #[command(
        after_help = "Each cluster keeps its smallest doc_id. Probability that two documents with Jaccard s share a band: 1 - (1 - s^rows)^bands.\n\nExamples:\n  galactus dedup minhash runs/run-abc runs/\n  galactus dedup minhash runs/run-abc runs/ --sample-pairs 20"
    )]
    Minhash {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Words per shingle.
        #[arg(long, default_value_t = MinhashOptions::default().shingle_words)]
        shingle_words: NonZeroUsize,
        /// LSH bands.
        #[arg(long, default_value_t = MinhashOptions::default().bands)]
        bands: NonZeroUsize,
        /// MinHash values per band.
        #[arg(long, default_value_t = MinhashOptions::default().rows)]
        rows: NonZeroUsize,
        /// Exact Jaccard at or above which candidates are duplicates; 0 trusts the bands.
        #[arg(long, default_value_t = MinhashOptions::default().threshold)]
        threshold: f64,
        /// Seeds the hash functions.
        #[arg(long, default_value_t = MinhashOptions::default().seed)]
        seed: u64,
        /// Memory in MiB for band rows before they spill to disk.
        #[arg(long, default_value_t = MinhashOptions::default().memory_bytes.get() >> 20)]
        memory_mib: usize,
        /// Worker threads [default: all cores]. Results do not depend on it.
        #[arg(long)]
        threads: Option<NonZeroUsize>,
        /// Write this many candidate pairs per 0.1 similarity band to pairs.parquet.
        #[arg(long)]
        sample_pairs: Option<NonZeroUsize>,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = MinhashOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Keep the newest copy of each URL, by date.
    #[command(
        after_help = "Rows without a URL are kept. Ties and rows without a date keep the earliest copy.\n\nExample:\n  galactus dedup url runs/run-abc runs/"
    )]
    Url {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = UrlOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
    /// Remove lines repeated across many documents (Llama 3).
    #[command(
        after_help = "Each bucket of documents is counted, then every copy of a line seen more than --max-repeats times in it is removed.\n\nExample:\n  galactus dedup lines runs/run-abc runs/"
    )]
    Lines {
        /// A completed Galactus run directory.
        input: PathBuf,
        /// The parent directory for the new run.
        destination: PathBuf,
        /// Remove a line seen more than this many times in its bucket.
        #[arg(long, default_value_t = LinesOptions::default().max_repeats)]
        max_repeats: u32,
        /// Documents per counting bucket.
        #[arg(long, default_value_t = LinesOptions::default().bucket_docs)]
        bucket_docs: NonZeroU64,
        /// Rows per read batch (1–4,096).
        #[arg(long, default_value_t = LinesOptions::default().batch_rows)]
        batch_rows: NonZeroUsize,
        /// Do not read or store results in the local cache.
        #[arg(long)]
        no_cache: bool,
    },
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Update { check } => {
            let info = update::run(check)?;
            terminal::update(&info.current, &info.latest, &info.status)
                .context("write update summary")
        }
        Command::Lineage {
            input,
            destination,
            batch_rows,
            no_cache,
        } => {
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Verifying");
            let result = lineage(
                &input,
                &destination,
                LineageOptions { batch_rows },
                |progress: LineageProgress| {
                    bar.set_message(match progress.phase {
                        LineagePhase::Verify => "Verifying",
                        LineagePhase::Decisions => "Decisions",
                        LineagePhase::Sequences => "Sequences",
                        LineagePhase::Tokens => "Tokens",
                        LineagePhase::Write => "Writing",
                    });
                    terminal::advance(&bar, progress.total, progress.done);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::lineage(&output, &stats).context("write lineage summary")
        }
        Command::Trace {
            lineage,
            sequence_id,
            doc,
            source,
            preview,
            json,
        } => {
            let target = match (sequence_id, doc) {
                (Some(id), None) => TraceTarget::Sequence(id),
                (None, Some(doc)) => TraceTarget::Document(doc),
                _ => anyhow::bail!("give a sequence ID or --doc, not both"),
            };
            let result = trace(
                &lineage,
                &target,
                TraceOptions {
                    source,
                    preview_bytes: preview,
                },
            )?;
            if json {
                serde_json::to_writer(std::io::stdout().lock(), &result)
                    .context("write trace JSON")?;
                println!();
                Ok(())
            } else {
                terminal::trace(&result).context("write trace")
            }
        }
        Command::Cache { command } => match command {
            CacheCommand::List => {
                let entries = galactus_core::cache_list()?;
                terminal::cache_list(&entries).context("write cache list")
            }
            CacheCommand::Prune { max_mib } => {
                let max_bytes = u64::try_from(max_mib)
                    .ok()
                    .and_then(|mib| mib.checked_mul(1 << 20))
                    .context("--max-mib must fit in memory addresses")?;
                let removed = galactus_core::cache_prune(max_bytes)?;
                terminal::cache_pruned(removed, max_mib).context("write cache prune summary")
            }
        },
        Command::Decontaminate {
            input,
            destination,
            benchmarks,
            benchmark_dir,
            ngram,
            keep_contaminated,
            max_ngrams,
            batch_rows,
            no_cache,
        } => {
            terminal::apply_no_cache(no_cache);
            let options = DecontaminateOptions {
                benchmarks: benchmarks.into_iter().map(Benchmark::from).collect(),
                benchmark_dir,
                ngram,
                keep_contaminated,
                max_ngrams,
                batch_rows,
            };
            let bar = terminal::progress("Decontaminate");
            let result = decontaminate(
                &input,
                &destination,
                options,
                |progress: DecontaminateProgress| {
                    terminal::advance(&bar, progress.rows_total, progress.rows_read);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::decontaminate(&output, &stats).context("write decontamination summary")
        }
        Command::Tokenize {
            input,
            destination,
            vocab_size,
            sample_mib,
            held_out,
            tokenizer,
            threads,
            batch_rows,
            no_cache,
        } => {
            let sample_bytes = sample_mib
                .checked_mul(1 << 20)
                .and_then(NonZeroU64::new)
                .context("--sample-mib must be at least 1")?;
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Sampling");
            let result = tokenize(
                &input,
                &destination,
                TokenizeOptions {
                    vocab_size,
                    sample_bytes,
                    held_out,
                    tokenizer,
                    threads,
                    batch_rows,
                },
                |progress: TokenizeProgress| {
                    bar.set_message(match progress.phase {
                        TokenizePhase::Sample => "Sampling",
                        TokenizePhase::Train => "Training",
                        TokenizePhase::Encode => "Encoding",
                    });
                    terminal::advance(&bar, progress.rows_total, progress.rows_done);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::tokenize(&output, &stats).context("write tokenize summary")
        }
        Command::Pack {
            input,
            destination,
            seq_len,
            open_sequences,
            strategy,
            eos,
            pad,
            seed,
            memory_mib,
            threads,
            batch_rows,
            no_cache,
        } => {
            let memory_bytes = memory_mib
                .checked_mul(1 << 20)
                .and_then(NonZeroU64::new)
                .context("--memory-mib must be at least 1")?;
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Packing");
            let result = pack(
                &input,
                &destination,
                PackOptions {
                    seq_len,
                    open_sequences,
                    strategy: strategy.into(),
                    eos,
                    pad,
                    seed,
                    memory_bytes,
                    threads,
                    batch_rows,
                },
                |progress: PackProgress| {
                    bar.set_message(match progress.phase {
                        PackPhase::Pack => "Packing",
                        PackPhase::Write => "Writing",
                    });
                    terminal::advance(&bar, progress.total, progress.done);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::pack(&output, &stats).context("write pack summary")
        }
        Command::Filter {
            input,
            destination,
            recipe,
            rules,
            batch_rows,
            audit,
            no_cache,
        } => {
            terminal::apply_no_cache(no_cache);
            let selection = match recipe {
                Some(QualityRecipe::GopherV1) => QualitySelection::gopher(),
                Some(QualityRecipe::FinewebQualityV1) => QualitySelection::fineweb(),
                None => QualitySelection::explicit(rules)?,
            };
            let options = QualityOptions {
                batch_rows,
                selection,
                audit,
            };
            let bar = terminal::progress("Quality filter");
            let result = quality_filter(
                &input,
                &destination,
                options,
                |progress: QualityProgress| {
                    terminal::advance(&bar, progress.rows_total, progress.rows_read);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::quality(&output, &stats).context("write quality filter summary")
        }
        Command::Ingest {
            mut paths,
            output,
            batch_rows,
            limit,
            no_cache,
        } => {
            terminal::apply_no_cache(no_cache);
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
                    no_cache,
                },
        } => {
            terminal::apply_no_cache(no_cache);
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
                    filter_mib,
                    count_false_positives,
                    batch_rows,
                    no_cache,
                },
        } => {
            let filter_bytes = filter_mib
                .checked_mul(1 << 20)
                .and_then(NonZeroUsize::new)
                .context("--filter-mib must be at least 1 and fit in memory addresses")?;
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Bloom dedup");
            let result = bloom_dedup(
                &input,
                &destination,
                BloomOptions {
                    batch_rows,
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
        Command::Dedup {
            method:
                Dedup::Minhash {
                    input,
                    destination,
                    shingle_words,
                    bands,
                    rows,
                    threshold,
                    seed,
                    memory_mib,
                    threads,
                    sample_pairs,
                    batch_rows,
                    no_cache,
                },
        } => {
            ensure!(
                (0.0..=1.0).contains(&threshold),
                "--threshold must be between 0 and 1"
            );
            let memory_bytes = memory_mib
                .checked_mul(1 << 20)
                .and_then(NonZeroUsize::new)
                .context("--memory-mib must be at least 1 and fit in memory addresses")?;
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Signatures");
            let result = minhash_dedup(
                &input,
                &destination,
                MinhashOptions {
                    batch_rows,
                    shingle_words,
                    bands,
                    rows,
                    threshold,
                    seed,
                    memory_bytes,
                    threads,
                    sample_pairs,
                },
                |progress: MinhashProgress| {
                    bar.set_message(match progress.phase {
                        MinhashPhase::Signatures => "Signatures",
                        MinhashPhase::Verify => "Verifying",
                        MinhashPhase::Write => "Writing",
                    });
                    terminal::advance(&bar, progress.rows_total, progress.rows_done);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::minhash(&output, &stats).context("write MinHash dedup summary")?;
            Ok(())
        }
        Command::Dedup {
            method:
                Dedup::Url {
                    input,
                    destination,
                    batch_rows,
                    no_cache,
                },
        } => {
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("URL dedup");
            let result = url_dedup(
                &input,
                &destination,
                UrlOptions { batch_rows },
                |progress: UrlProgress| {
                    terminal::advance(&bar, progress.rows_total, progress.rows_read)
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::url(&output, &stats).context("write URL dedup summary")?;
            Ok(())
        }
        Command::Dedup {
            method:
                Dedup::Lines {
                    input,
                    destination,
                    max_repeats,
                    bucket_docs,
                    batch_rows,
                    no_cache,
                },
        } => {
            terminal::apply_no_cache(no_cache);
            let bar = terminal::progress("Line dedup");
            let result = line_dedup(
                &input,
                &destination,
                LinesOptions {
                    batch_rows,
                    max_repeats,
                    bucket_docs,
                },
                |progress: LinesProgress| {
                    terminal::advance(&bar, progress.rows_total, progress.rows_read);
                },
            );
            bar.finish_and_clear();
            let (output, stats) = result?;
            terminal::lines(&output, &stats).context("write line dedup summary")?;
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
