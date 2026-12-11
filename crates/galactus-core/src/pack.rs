//! Pack an encoded run into fixed-length training sequences (R7).
//!
//! Reads `tokens.parquet` from a `tokenize` run, appends the end-of-text
//! token to every document, cuts documents longer than the sequence length
//! the Ding et al. way, and places pieces with one of the
//! [`galactus_kernels::pack`] packers. Finished sequences are shuffled with a
//! fixed seed and written as:
//!
//! - `sequences.parquet`: `sequence_id`, `tokens` (exactly `seq_len`, padded
//!   at the tail), `valid_tokens`, `cu_seqlens` (`[0, …, valid_tokens]`, the
//!   segment boundaries a FlashAttention varlen kernel takes) and
//!   `position_ids` (restarting at 0 in every span, 0 over padding);
//! - `spans.parquet`: `sequence_id`, `doc_id`, `doc_offset`, `seq_offset`,
//!   `length`, zero-based and half-open, the end-of-text token counted as
//!   its document's last.
//!
//! # Shuffle
//!
//! Sequence `i` in packing order gets the key `xxh3_64(i, seed)`, and the
//! output is sorted by `(key, i)`. Keys are range-partitioned into buckets
//! sized from `memory_bytes`; each bucket is spilled, then sorted in memory
//! and written in bucket order. The order therefore depends only on the seed
//! and the packing, never on the memory budget, threads or batch size.
//!
//! # Memory
//!
//! `best-fit` holds `open_sequences × seq_len` tokens (4 MiB at 256 × 4096)
//! plus one input batch; `chunk` holds one sequence. `bfd` and `ffd` sort
//! every piece before placing any, so they hold every token: 4 bytes per
//! token, 5.3 GB for the 1.33 billion tokens of the R5 survivors. The
//! shuffle holds one bucket at a time.

use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use arrow_array::builder::{Int32Builder, ListBuilder, StringBuilder, UInt32Builder};
use arrow_array::cast::AsArray;
use arrow_array::types::UInt32Type;
use arrow_array::{Array, ArrayRef, RecordBatch, UInt32Array, UInt64Array};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use galactus_kernels::pack::{BestFit, Chunk, Fit, Sequence, fill, plan_decreasing};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use parquet::basic::Encoding;
use parquet::schema::types::ColumnPath;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tokenizers::Tokenizer;
use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::END_OF_TEXT;
use crate::ingest::{MAX_BATCH_ROWS, MAX_DECODED_BATCH_BYTES, PROGRESS_ROWS};
use crate::output::{Event, RunOutput, finish_parquet};

const STAGE: &str = "pack";
const SEQUENCES: &str = "sequences.parquet";
const SPANS: &str = "spans.parquet";
const TOKENIZER: &str = "tokenizer.json";
const SPILL: &str = ".spill";
/// Sequences per output batch.
const WRITE_BATCH: usize = 64;
/// Most shuffle buckets; macOS allows 256 open files by default.
const MAX_BUCKETS: u64 = 128;
/// Bumped whenever the same options could produce different output.
const SEMANTICS_VERSION: &str = "1";

/// How pieces are placed into sequences.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackStrategy {
    /// Online best fit in input order with at most `open_sequences` open.
    BestFit,
    /// Best-Fit-Decreasing over every piece (Ding et al. 2024).
    Bfd,
    /// First-Fit-Decreasing over every piece.
    Ffd,
    /// Concatenate and cut every `seq_len` tokens.
    Chunk,
}

/// Configuration for a pack run.
#[derive(Clone, Debug, Serialize)]
pub struct PackOptions {
    /// Tokens per sequence.
    pub seq_len: NonZeroU32,
    /// Most partly filled sequences `best-fit` holds.
    pub open_sequences: NonZeroUsize,
    /// Packer.
    pub strategy: PackStrategy,
    /// Token appended to every document, inside its span.
    pub eos: String,
    /// Token filling the tail of a sequence.
    pub pad: String,
    /// Seeds the shuffle of finished sequences.
    pub seed: u64,
    /// Memory for shuffle buckets before they spill to disk. Output does not
    /// depend on it.
    pub memory_bytes: NonZeroU64,
    /// Worker threads. `None` uses every core. Output does not depend on it.
    pub threads: Option<NonZeroUsize>,
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            // The main pretraining length of DeepSeek-V3, Qwen3 and GLM-4.5.
            seq_len: NonZeroU32::new(4096).unwrap(),
            // On the R5 survivors at L = 4096: 0.43% more sequences than the
            // minimum; K ≥ 1024 gains nothing more (0.429%), K = 16 costs 0.88%.
            open_sequences: NonZeroUsize::new(256).unwrap(),
            strategy: PackStrategy::BestFit,
            eos: END_OF_TEXT.to_owned(),
            pad: END_OF_TEXT.to_owned(),
            seed: 0,
            memory_bytes: NonZeroU64::new(512 << 20).unwrap(),
            threads: None,
            batch_rows: NonZeroUsize::new(256).unwrap(),
        }
    }
}

/// The step a pack run is in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackPhase {
    /// Reading documents and packing them; counts documents.
    Pack,
    /// Sorting shuffle buckets and writing; counts sequences.
    Write,
}

/// Work done in the current phase.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct PackProgress {
    /// Current phase.
    pub phase: PackPhase,
    /// Items the phase will process.
    pub total: u64,
    /// Items processed so far.
    pub done: u64,
}

/// Counts, measurements and time for a completed pack run.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PackStats {
    /// Documents read.
    pub documents: u64,
    /// Document tokens read, end-of-text not included.
    pub document_tokens: u64,
    /// Sequences written.
    pub sequences: u64,
    /// Sequence length.
    pub seq_len: u32,
    /// Valid tokens: document tokens plus one end-of-text per document.
    pub valid_tokens: u64,
    /// Padding tokens: `sequences × seq_len − valid_tokens`.
    pub padding_tokens: u64,
    /// `padding_tokens / (sequences × seq_len)`.
    pub padding_fraction: f64,
    /// The fewest sequences that could hold the valid tokens, `⌈valid / L⌉`.
    pub min_sequences: u64,
    /// `sequences − min_sequences`.
    pub extra_sequences: u64,
    /// Documents in more than one span.
    pub split_documents: u64,
    /// Tokens in spans that do not start their document, so cannot attend to
    /// its earlier tokens.
    pub lost_context_tokens: u64,
    /// Most sequences open at once (`best-fit` only).
    pub max_open_sequences: u64,
    /// Shuffle buckets.
    pub buckets: u64,
    /// Bytes spilled to disk by the shuffle.
    pub spill_bytes: u64,
    /// Bytes in `sequences.parquet`.
    pub sequences_bytes: u64,
    /// Bytes in `spans.parquet`.
    pub spans_bytes: u64,
    /// Spearman correlation of a sequence's mean document length with its
    /// position, in packing order.
    pub length_position_rho_packed: f64,
    /// The same, in output (shuffled) order; near 0 when the shuffle works.
    pub length_position_rho_shuffled: f64,
    /// Time reading and packing.
    pub pack_seconds: f64,
    /// Time sorting buckets and writing.
    pub write_seconds: f64,
    /// Time through publishing the run.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

/// Why a pack run could not complete.
#[derive(Debug)]
pub enum PackError {
    /// The input run, a document, the tokenizer or an option needs
    /// correction.
    Input(anyhow::Error),
    /// Packing, spilling, or writing and publishing the run failed. The
    /// directory has no manifest; retrying writes a fresh run.
    Run(anyhow::Error),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("invalid or unreadable pack input"),
            Self::Run(_) => f.write_str("pack run failed"),
        }
    }
}

impl std::error::Error for PackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) | Self::Run(error) => Some(error.as_ref()),
        }
    }
}

#[derive(Deserialize)]
struct TokenManifest {
    schema_version: u32,
    operation: String,
    tokenizer: String,
    tokens: String,
    rows: u64,
}

/// A published `tokenize` run.
struct TokenRun {
    path: PathBuf,
    tokens: PathBuf,
    tokenizer: PathBuf,
    rows: u64,
}

impl TokenRun {
    fn open(path: &Path) -> Result<Self> {
        let path = path
            .canonicalize()
            .with_context(|| format!("resolve {}", path.display()))?;
        let manifest_path = path.join("manifest.json");
        let manifest: TokenManifest = serde_json::from_slice(
            &fs::read(&manifest_path)
                .with_context(|| format!("read {}", manifest_path.display()))?,
        )
        .with_context(|| {
            format!(
                "parse {}; pack reads the output of `galactus tokenize`",
                manifest_path.display()
            )
        })?;
        ensure!(
            manifest.schema_version == 1 && manifest.operation == "tokenize",
            "{} is a {:?} run; pack reads the output of `galactus tokenize`",
            path.display(),
            manifest.operation
        );
        Ok(Self {
            tokens: path.join(&manifest.tokens),
            tokenizer: path.join(&manifest.tokenizer),
            rows: manifest.rows,
            path,
        })
    }

    /// A reader over `doc_id` and `tokens`, plus the total token count from
    /// Parquet metadata (an estimate: an empty list counts as one value).
    fn reader(&self, batch_rows: NonZeroUsize) -> Result<(ParquetRecordBatchReader, u64)> {
        let file =
            File::open(&self.tokens).with_context(|| format!("open {}", self.tokens.display()))?;
        let builder = ParquetRecordBatchReaderBuilder::try_new(file)
            .with_context(|| format!("read Parquet metadata from {}", self.tokens.display()))?;
        let rows = u64::try_from(builder.metadata().file_metadata().num_rows())
            .context("negative Parquet row count")?;
        ensure!(
            rows == self.rows,
            "{} has {rows} rows but its manifest says {}",
            self.tokens.display(),
            self.rows
        );
        let schema = builder.schema().clone();
        for (name, expected) in [
            ("doc_id", DataType::Utf8),
            (
                "tokens",
                DataType::List(Arc::new(Field::new("item", DataType::UInt32, false))),
            ),
        ] {
            let field = schema
                .field_with_name(name)
                .with_context(|| format!("{}: missing column {name:?}", self.tokens.display()))?;
            ensure!(
                field.data_type().equals_datatype(&expected),
                "{}: column {name:?} is {}, expected {expected}",
                self.tokens.display(),
                field.data_type()
            );
        }
        let leaf = builder
            .parquet_schema()
            .columns()
            .iter()
            .position(|column| column.path().parts()[0] == "tokens")
            .context("tokens column has no Parquet leaf")?;
        let values: i64 = builder
            .metadata()
            .row_groups()
            .iter()
            .map(|group| group.column(leaf).num_values())
            .sum();
        let indices = ["doc_id", "tokens"].map(|name| schema.index_of(name).expect("checked"));
        let projection = ProjectionMask::roots(builder.parquet_schema(), indices);
        let reader = builder
            .with_projection(projection)
            .with_batch_size(batch_rows.get())
            .build()
            .with_context(|| format!("build reader for {}", self.tokens.display()))?;
        Ok((reader, u64::try_from(values).unwrap_or(0)))
    }
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    tokenizer: &'static str,
    sequences: &'static str,
    spans: &'static str,
    rows: u64,
    eos_id: u32,
    pad_id: u32,
    options: &'a PackOptions,
}

/// Pack every document of the `tokenize` run at `input` into a fresh run
/// under `destination`.
///
/// Output does not depend on `threads`, `memory_bytes` or `batch_rows`.
///
/// # Errors
///
/// [`PackError::Input`] for the input run, its tokenizer, a document too long
/// to count in `u32`, or the options; [`PackError::Run`] for packing,
/// spilling or publication. Retrying after fixing the cause writes a fresh
/// run; an incomplete directory has no manifest.
pub fn pack(
    input: &Path,
    destination: &Path,
    options: PackOptions,
    mut on_progress: impl FnMut(PackProgress),
) -> Result<(PathBuf, PackStats), PackError> {
    let start = Instant::now();
    validate(&options).map_err(PackError::Input)?;
    let input = TokenRun::open(input).map_err(PackError::Input)?;
    let tokenizer_bytes = fs::read(&input.tokenizer)
        .with_context(|| format!("read {}", input.tokenizer.display()))
        .map_err(PackError::Input)?;
    let (eos, pad) = special_ids(&tokenizer_bytes, &options)
        .with_context(|| format!("look up tokens in {}", input.tokenizer.display()))
        .map_err(PackError::Input)?;

    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| -> Result<String> {
            let tokens = crate::cache::run_fingerprint(&input.path, &input.tokens)?;
            let tokenizer =
                crate::cache::fingerprint(&[&String::from_utf8_lossy(&tokenizer_bytes)]);
            let options = crate::cache::canonical_options(
                &options,
                &["memory_bytes", "threads", "batch_rows"],
            );
            Ok(crate::cache::fingerprint(&[
                STAGE,
                SEMANTICS_VERSION,
                &tokens,
                &tokenizer,
                &options,
            ]))
        })
        .transpose()
        .map_err(PackError::Input)?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<PackStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            STAGE,
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(PackProgress {
            phase: PackPhase::Write,
            total: stats.sequences,
            done: stats.sequences,
        });
        return Ok((path, stats));
    }

    let mut builder = rayon::ThreadPoolBuilder::new();
    if let Some(threads) = options.threads {
        builder = builder.num_threads(threads.get());
    }
    let pool = builder
        .build()
        .context("start worker threads")
        .map_err(PackError::Run)?;
    let mut output = RunOutput::create_in(destination).map_err(PackError::Run)?;
    let result = run(
        &input,
        &options,
        &tokenizer_bytes,
        Special { eos, pad },
        &pool,
        &mut output,
        start,
        &mut on_progress,
    );
    let stats = match result {
        Ok(stats) => stats,
        Err(error) => {
            let _ = output.event::<()>(
                STAGE,
                start,
                Event::Failed {
                    message: format!("{error:#}"),
                },
            );
            return Err(error);
        }
    };
    let path = output.path().to_owned();
    let manifest = Manifest {
        schema_version: 1,
        operation: STAGE,
        input: &input.path,
        tokenizer: TOKENIZER,
        sequences: SEQUENCES,
        spans: SPANS,
        rows: stats.sequences,
        eos_id: eos,
        pad_id: pad,
        options: &options,
    };
    output.publish(&stats, &manifest).map_err(PackError::Run)?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        // A failed store only costs a recompute next time.
        let _ = crate::cache::store(root, key, STAGE, &path);
        crate::cache::record(
            root,
            STAGE,
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}

fn validate(options: &PackOptions) -> Result<()> {
    ensure!(
        options.batch_rows.get() <= MAX_BATCH_ROWS,
        "batch rows must be at most {MAX_BATCH_ROWS}"
    );
    let sequence_bytes = u64::from(options.seq_len.get()) * 4;
    ensure!(
        options.memory_bytes.get() >= sequence_bytes,
        "--memory-mib must hold at least one sequence ({sequence_bytes} bytes at --seq-len {})",
        options.seq_len
    );
    ensure!(
        i32::try_from(options.seq_len.get()).is_ok(),
        "--seq-len must fit cu_seqlens' int32, got {}",
        options.seq_len
    );
    Ok(())
}

#[derive(Clone, Copy)]
struct Special {
    eos: u32,
    pad: u32,
}

fn special_ids(tokenizer: &[u8], options: &PackOptions) -> Result<(u32, u32)> {
    let tokenizer = Tokenizer::from_bytes(tokenizer).map_err(|error| anyhow::anyhow!(error))?;
    let id = |name: &str, flag: &str| {
        tokenizer
            .token_to_id(name)
            .with_context(|| format!("{flag} {name:?} is not in the vocabulary"))
    };
    Ok((id(&options.eos, "--eos")?, id(&options.pad, "--pad")?))
}

/// One finished sequence on its way through the shuffle.
struct Record {
    key: u64,
    index: u64,
    tokens: Vec<u32>,
    spans: Vec<SpanRecord>,
}

struct SpanRecord {
    doc_id: Arc<str>,
    doc_tokens: u32,
    doc_offset: u32,
    seq_offset: u32,
    len: u32,
}

impl Record {
    fn mean_doc_tokens(&self) -> f64 {
        let sum: f64 = self.spans.iter().map(|s| f64::from(s.doc_tokens)).sum();
        sum / self.spans.len() as f64
    }

    fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(&self.key.to_le_bytes())?;
        out.write_all(&self.index.to_le_bytes())?;
        out.write_all(&(self.tokens.len() as u32).to_le_bytes())?;
        out.write_all(&(self.spans.len() as u32).to_le_bytes())?;
        for token in &self.tokens {
            out.write_all(&token.to_le_bytes())?;
        }
        for span in &self.spans {
            for value in [span.doc_tokens, span.doc_offset, span.seq_offset, span.len] {
                out.write_all(&value.to_le_bytes())?;
            }
            out.write_all(&(span.doc_id.len() as u32).to_le_bytes())?;
            out.write_all(span.doc_id.as_bytes())?;
        }
        Ok(())
    }

    /// The next record, or `None` at a clean end of file.
    fn read(input: &mut impl Read) -> Result<Option<Self>> {
        let mut key = [0; 8];
        match input.read_exact(&mut key) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(error).context("read spilled sequence"),
        }
        let index = read_u64(input)?;
        let n_tokens = read_u32(input)? as usize;
        let n_spans = read_u32(input)? as usize;
        let mut tokens = Vec::with_capacity(n_tokens);
        for _ in 0..n_tokens {
            tokens.push(read_u32(input)?);
        }
        let mut spans = Vec::with_capacity(n_spans);
        for _ in 0..n_spans {
            let doc_tokens = read_u32(input)?;
            let doc_offset = read_u32(input)?;
            let seq_offset = read_u32(input)?;
            let len = read_u32(input)?;
            let mut id = vec![0; read_u32(input)? as usize];
            input
                .read_exact(&mut id)
                .context("truncated spill record")?;
            spans.push(SpanRecord {
                doc_id: String::from_utf8(id).context("spilled doc_id")?.into(),
                doc_tokens,
                doc_offset,
                seq_offset,
                len,
            });
        }
        Ok(Some(Self {
            key: u64::from_le_bytes(key),
            index,
            tokens,
            spans,
        }))
    }
}

fn read_u32(input: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    input
        .read_exact(&mut bytes)
        .context("truncated spill record")?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(input: &mut impl Read) -> Result<u64> {
    let mut bytes = [0; 8];
    input
        .read_exact(&mut bytes)
        .context("truncated spill record")?;
    Ok(u64::from_le_bytes(bytes))
}

/// Range-partitions sequences by shuffle key into spill files.
struct Shuffle {
    dir: PathBuf,
    seed: u64,
    files: Vec<BufWriter<File>>,
    next_index: u64,
    bytes: u64,
    /// Mean document length per sequence, in packing order.
    packed_means: Vec<f64>,
}

impl Shuffle {
    fn create(run: &Path, seed: u64, buckets: u64) -> Result<Self> {
        let dir = run.join(SPILL);
        fs::create_dir(&dir).with_context(|| format!("create {}", dir.display()))?;
        let files = (0..buckets)
            .map(|b| {
                let path = dir.join(format!("{b:03}.bin"));
                File::create_new(&path)
                    .map(|file| BufWriter::with_capacity(1 << 20, file))
                    .with_context(|| format!("create {}", path.display()))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            dir,
            seed,
            files,
            next_index: 0,
            bytes: 0,
            packed_means: Vec::new(),
        })
    }

    fn bucket(&self, key: u64) -> usize {
        ((u128::from(key) * self.files.len() as u128) >> 64) as usize
    }

    fn add(&mut self, sequence: Sequence<Arc<str>>) -> Result<()> {
        let index = self.next_index;
        self.next_index += 1;
        let record = Record {
            key: xxh3_64_with_seed(&index.to_le_bytes(), self.seed),
            index,
            tokens: sequence.tokens,
            spans: sequence
                .spans
                .into_iter()
                .map(|span| SpanRecord {
                    doc_id: span.doc,
                    doc_tokens: span.doc_tokens,
                    doc_offset: span.doc_offset,
                    seq_offset: span.seq_offset,
                    len: span.len,
                })
                .collect(),
        };
        self.packed_means.push(record.mean_doc_tokens());
        let bucket = self.bucket(record.key);
        let mut counter = CountingWriter {
            inner: &mut self.files[bucket],
            bytes: 0,
        };
        record
            .write(&mut counter)
            .context("spill a packed sequence")?;
        self.bytes += counter.bytes;
        Ok(())
    }

    fn finish(self) -> Result<SpilledBuckets> {
        let mut paths = Vec::with_capacity(self.files.len());
        for (b, file) in self.files.into_iter().enumerate() {
            file.into_inner()
                .map_err(|error| error.into_error())
                .context("flush spill file")?;
            paths.push(self.dir.join(format!("{b:03}.bin")));
        }
        Ok(SpilledBuckets {
            dir: self.dir,
            paths,
            sequences: self.next_index,
            bytes: self.bytes,
            packed_means: self.packed_means,
        })
    }
}

struct CountingWriter<'a, W> {
    inner: &'a mut W,
    bytes: u64,
}

impl<W: Write> Write for CountingWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

struct SpilledBuckets {
    dir: PathBuf,
    paths: Vec<PathBuf>,
    sequences: u64,
    bytes: u64,
    packed_means: Vec<f64>,
}

/// Running totals over packed sequences.
#[derive(Default)]
struct Totals {
    documents: u64,
    document_tokens: u64,
    valid_tokens: u64,
    split_documents: u64,
    lost_context_tokens: u64,
}

impl Totals {
    fn observe(&mut self, sequence: &Sequence<Arc<str>>) {
        self.valid_tokens += sequence.tokens.len() as u64;
        for span in &sequence.spans {
            if span.doc_offset > 0 {
                self.lost_context_tokens += u64::from(span.len);
            } else if span.len < span.doc_tokens {
                self.split_documents += 1;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    input: &TokenRun,
    options: &PackOptions,
    tokenizer: &[u8],
    special: Special,
    pool: &rayon::ThreadPool,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(PackProgress),
) -> Result<PackStats, PackError> {
    output
        .event(STAGE, start, Event::Started(options))
        .map_err(PackError::Run)?;
    output
        .write_file(TOKENIZER, tokenizer)
        .map_err(PackError::Run)?;
    let (reader, values) = input.reader(options.batch_rows).map_err(PackError::Input)?;
    let l = options.seq_len.get();
    // Spill bytes per sequence: L tokens plus about 48 bytes per span.
    let estimate = (values + input.rows) * 4 + input.rows * 48;
    let buckets = (estimate * 5 / 4)
        .div_ceil(options.memory_bytes.get())
        .clamp(1, MAX_BUCKETS);
    let mut shuffle =
        Shuffle::create(output.path(), options.seed, buckets).map_err(PackError::Run)?;

    let mut totals = Totals::default();
    let mut progress = PackProgress {
        phase: PackPhase::Pack,
        total: input.rows,
        done: 0,
    };
    on_progress(progress);
    output
        .event(STAGE, start, Event::Progress(progress))
        .map_err(PackError::Run)?;
    let mut last_event = 0;
    let mut finished = Vec::new();
    let emit = |finished: &mut Vec<Sequence<Arc<str>>>,
                totals: &mut Totals,
                shuffle: &mut Shuffle|
     -> Result<(), PackError> {
        for sequence in finished.drain(..) {
            totals.observe(&sequence);
            shuffle.add(sequence).map_err(PackError::Run)?;
        }
        Ok(())
    };

    let mut max_open = 0;
    match options.strategy {
        PackStrategy::BestFit | PackStrategy::Chunk => {
            enum Online {
                BestFit(BestFit<Arc<str>>),
                Chunk(Chunk<Arc<str>>),
            }
            let mut packer = match options.strategy {
                PackStrategy::BestFit => Online::BestFit(BestFit::new(
                    options.seq_len,
                    special.eos,
                    options.open_sequences,
                )),
                _ => Online::Chunk(Chunk::new(options.seq_len, special.eos)),
            };
            for batch in reader {
                let batch = checked(batch, progress.done).map_err(PackError::Input)?;
                let (ids, lists, values) = columns(&batch).map_err(PackError::Input)?;
                let offsets = lists.value_offsets();
                for row in 0..batch.num_rows() {
                    let tokens = &values.values()[offsets[row] as usize..offsets[row + 1] as usize];
                    let doc: Arc<str> = ids.value(row).into();
                    totals.documents += 1;
                    totals.document_tokens += tokens.len() as u64;
                    let pushed = match &mut packer {
                        Online::BestFit(p) => p.push(doc, tokens, &mut finished),
                        Online::Chunk(p) => p.push(doc, tokens, &mut finished),
                    };
                    pushed
                        .with_context(|| format!("document row {}", progress.done + row as u64))
                        .map_err(PackError::Input)?;
                    emit(&mut finished, &mut totals, &mut shuffle)?;
                }
                progress.done += batch.num_rows() as u64;
                on_progress(progress);
                if progress.done - last_event >= PROGRESS_ROWS {
                    output
                        .event(STAGE, start, Event::Progress(progress))
                        .map_err(PackError::Run)?;
                    last_event = progress.done;
                }
            }
            match packer {
                Online::BestFit(p) => {
                    max_open = p.max_open() as u64;
                    p.finish(&mut finished);
                }
                Online::Chunk(p) => p.finish(&mut finished),
            }
            emit(&mut finished, &mut totals, &mut shuffle)?;
        }
        PackStrategy::Bfd | PackStrategy::Ffd => {
            // Every token stays in memory until the plan is filled.
            let mut doc_ids: Vec<Arc<str>> = Vec::with_capacity(input.rows as usize);
            let mut starts: Vec<usize> = Vec::with_capacity(input.rows as usize + 1);
            let mut flat: Vec<u32> = Vec::with_capacity(values as usize);
            let mut lengths: Vec<u32> = Vec::with_capacity(input.rows as usize);
            starts.push(0);
            for batch in reader {
                let batch = checked(batch, progress.done).map_err(PackError::Input)?;
                let (ids, lists, values) = columns(&batch).map_err(PackError::Input)?;
                let offsets = lists.value_offsets();
                for row in 0..batch.num_rows() {
                    let tokens = &values.values()[offsets[row] as usize..offsets[row + 1] as usize];
                    let total = galactus_kernels::pack::document_tokens(tokens)
                        .with_context(|| format!("document row {}", progress.done + row as u64))
                        .map_err(PackError::Input)?;
                    doc_ids.push(ids.value(row).into());
                    flat.extend_from_slice(tokens);
                    starts.push(flat.len());
                    lengths.push(total);
                    totals.documents += 1;
                    totals.document_tokens += tokens.len() as u64;
                }
                progress.done += batch.num_rows() as u64;
                on_progress(progress);
            }
            let fit = if options.strategy == PackStrategy::Bfd {
                Fit::Best
            } else {
                Fit::First
            };
            for planned in plan_decreasing(&lengths, options.seq_len, fit) {
                finished.push(fill(&planned, special.eos, |doc| {
                    (doc_ids[doc].clone(), &flat[starts[doc]..starts[doc + 1]])
                }));
                emit(&mut finished, &mut totals, &mut shuffle)?;
            }
        }
    }
    if progress.done != input.rows {
        return Err(PackError::Input(anyhow::anyhow!(
            "read {} rows but the manifest says {}",
            progress.done,
            input.rows
        )));
    }
    let pack_seconds = start.elapsed().as_secs_f64();

    let spilled = shuffle.finish().map_err(PackError::Run)?;
    let write_start = Instant::now();
    let written = write_outputs(&spilled, l, special.pad, pool, output, start, on_progress)
        .map_err(PackError::Run)?;
    fs::remove_dir_all(&spilled.dir)
        .with_context(|| format!("remove {}", spilled.dir.display()))
        .map_err(PackError::Run)?;

    let sequences = spilled.sequences;
    let capacity = sequences * u64::from(l);
    let min_sequences = totals.valid_tokens.div_ceil(u64::from(l));
    let stats = PackStats {
        documents: totals.documents,
        document_tokens: totals.document_tokens,
        sequences,
        seq_len: l,
        valid_tokens: totals.valid_tokens,
        padding_tokens: capacity - totals.valid_tokens,
        padding_fraction: if capacity == 0 {
            0.0
        } else {
            (capacity - totals.valid_tokens) as f64 / capacity as f64
        },
        min_sequences,
        extra_sequences: sequences - min_sequences,
        split_documents: totals.split_documents,
        lost_context_tokens: totals.lost_context_tokens,
        max_open_sequences: max_open,
        buckets,
        spill_bytes: spilled.bytes,
        sequences_bytes: written.sequences_bytes,
        spans_bytes: written.spans_bytes,
        length_position_rho_packed: spearman(&spilled.packed_means),
        length_position_rho_shuffled: spearman(&written.shuffled_means),
        pack_seconds,
        write_seconds: write_start.elapsed().as_secs_f64(),
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    output
        .event(STAGE, start, Event::Finished(&stats))
        .map_err(PackError::Run)?;
    Ok(stats)
}

fn checked(
    batch: std::result::Result<RecordBatch, arrow_schema::ArrowError>,
    first: u64,
) -> Result<RecordBatch> {
    let batch = batch.with_context(|| format!("decode tokens from row {first}"))?;
    ensure!(
        batch.get_array_memory_size() <= MAX_DECODED_BATCH_BYTES,
        "decoded batch exceeds {MAX_DECODED_BATCH_BYTES} bytes; reduce --batch-rows"
    );
    Ok(batch)
}

fn columns(
    batch: &RecordBatch,
) -> Result<(
    &arrow_array::StringArray,
    &arrow_array::ListArray,
    &UInt32Array,
)> {
    let ids = batch
        .column_by_name("doc_id")
        .and_then(|array| array.as_string_opt::<i32>())
        .context("expected UTF-8 column \"doc_id\"")?;
    let lists = batch
        .column_by_name("tokens")
        .and_then(|array| array.as_list_opt::<i32>())
        .context("expected list column \"tokens\"")?;
    ensure!(
        ids.null_count() == 0 && lists.null_count() == 0,
        "doc_id and tokens must not be null"
    );
    let values = lists.values().as_primitive::<UInt32Type>();
    Ok((ids, lists, values))
}

struct Written {
    sequences_bytes: u64,
    spans_bytes: u64,
    shuffled_means: Vec<f64>,
}

fn list_field(item: DataType) -> DataType {
    DataType::List(Arc::new(Field::new("item", item, false)))
}

fn write_outputs(
    spilled: &SpilledBuckets,
    l: u32,
    pad: u32,
    pool: &rayon::ThreadPool,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(PackProgress),
) -> Result<Written> {
    let sequence_schema: SchemaRef = Arc::new(Schema::new(vec![
        Field::new("sequence_id", DataType::UInt64, false),
        Field::new("tokens", list_field(DataType::UInt32), false),
        Field::new("valid_tokens", DataType::UInt32, false),
        Field::new("cu_seqlens", list_field(DataType::Int32), false),
        Field::new("position_ids", list_field(DataType::Int32), false),
    ]));
    let span_schema: SchemaRef = Arc::new(Schema::new(vec![
        Field::new("sequence_id", DataType::UInt64, false),
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("doc_offset", DataType::UInt32, false),
        Field::new("seq_offset", DataType::UInt32, false),
        Field::new("length", DataType::UInt32, false),
    ]));
    // Position ids climb by one inside a span: delta encoding stores a run
    // of a whole span in a few bytes, where dictionary encoding needs about
    // 12 bits per token at L = 4096.
    let positions = ColumnPath::new(vec![
        "position_ids".to_owned(),
        "list".to_owned(),
        "item".to_owned(),
    ]);
    let mut sequences = output
        .writer_with(SEQUENCES, sequence_schema.clone(), |props| {
            props
                .set_column_dictionary_enabled(positions.clone(), false)
                .set_column_encoding(positions.clone(), Encoding::DELTA_BINARY_PACKED)
        })
        .context("open sequences.parquet")?;
    let mut spans = output
        .writer(SPANS, span_schema.clone())
        .context("open spans.parquet")?;

    let mut progress = PackProgress {
        phase: PackPhase::Write,
        total: spilled.sequences,
        done: 0,
    };
    on_progress(progress);
    output.event(STAGE, start, Event::Progress(progress))?;
    let mut next_id = 0u64;
    let mut shuffled_means = Vec::with_capacity(spilled.sequences as usize);
    // Batches of exactly WRITE_BATCH run across bucket boundaries, so the
    // Parquet pages, and with them the file bytes, do not depend on how many
    // buckets the memory budget made.
    let mut pending: Vec<Record> = Vec::new();
    let mut write = |chunk: &[Record], next_id: &mut u64| -> Result<()> {
        let first = *next_id;
        let (sequence_batch, span_batch) = pool.install(|| {
            rayon::join(
                || sequence_columns(&sequence_schema, chunk, first, l, pad),
                || span_columns(&span_schema, chunk, first),
            )
        });
        sequences
            .write(&sequence_batch?)
            .context("write sequences.parquet")?;
        spans.write(&span_batch?).context("write spans.parquet")?;
        shuffled_means.extend(chunk.iter().map(Record::mean_doc_tokens));
        *next_id += chunk.len() as u64;
        Ok(())
    };
    for path in &spilled.paths {
        let mut reader = BufReader::with_capacity(
            1 << 20,
            File::open(path).with_context(|| format!("open {}", path.display()))?,
        );
        let mut records = Vec::new();
        while let Some(record) = Record::read(&mut reader)? {
            records.push(record);
        }
        pool.install(|| records.par_sort_unstable_by_key(|r| (r.key, r.index)));
        pending.append(&mut records);
        let full = pending.len() / WRITE_BATCH * WRITE_BATCH;
        let carry = pending.split_off(full);
        for chunk in pending.chunks(WRITE_BATCH) {
            write(chunk, &mut next_id)?;
        }
        pending = carry;
        progress.done = next_id;
        on_progress(progress);
        output.event(STAGE, start, Event::Progress(progress))?;
    }
    if !pending.is_empty() {
        write(&pending, &mut next_id)?;
        progress.done = next_id;
        on_progress(progress);
    }
    drop(write);
    if next_id != spilled.sequences {
        bail!(
            "shuffle lost sequences: spilled {}, read back {next_id}",
            spilled.sequences
        );
    }
    Ok(Written {
        sequences_bytes: finish_parquet(sequences, SEQUENCES)?,
        spans_bytes: finish_parquet(spans, SPANS)?,
        shuffled_means,
    })
}

fn sequence_columns(
    schema: &SchemaRef,
    records: &[Record],
    first: u64,
    l: u32,
    pad: u32,
) -> Result<RecordBatch> {
    let l = l as usize;
    let item = |t: DataType| Field::new("item", t, false);
    let mut tokens = ListBuilder::with_capacity(
        UInt32Builder::with_capacity(records.len() * l),
        records.len(),
    )
    .with_field(item(DataType::UInt32));
    let mut cu = ListBuilder::new(Int32Builder::new()).with_field(item(DataType::Int32));
    let mut positions = ListBuilder::with_capacity(
        Int32Builder::with_capacity(records.len() * l),
        records.len(),
    )
    .with_field(item(DataType::Int32));
    // validate() checked that L fits in i32.
    let ramp: Vec<i32> = (0..l as i32).collect();
    let mut valid = Vec::with_capacity(records.len());
    for record in records {
        let n = record.tokens.len();
        tokens.values().append_slice(&record.tokens);
        tokens.values().append_value_n(pad, l - n);
        tokens.append(true);
        for span in &record.spans {
            cu.values().append_value(span.seq_offset as i32);
            positions.values().append_slice(&ramp[..span.len as usize]);
        }
        cu.values().append_value(n as i32);
        cu.append(true);
        positions.values().append_value_n(0, l - n);
        positions.append(true);
        valid.push(n as u32);
    }
    let ids = UInt64Array::from_iter_values(first..first + records.len() as u64);
    let columns: Vec<ArrayRef> = vec![
        Arc::new(ids),
        Arc::new(tokens.finish()),
        Arc::new(UInt32Array::from(valid)),
        Arc::new(cu.finish()),
        Arc::new(positions.finish()),
    ];
    RecordBatch::try_new(schema.clone(), columns).context("assemble a sequences batch")
}

fn span_columns(schema: &SchemaRef, records: &[Record], first: u64) -> Result<RecordBatch> {
    let mut sequence_id = Vec::new();
    let mut doc_id = StringBuilder::new();
    let mut doc_offset = Vec::new();
    let mut seq_offset = Vec::new();
    let mut length = Vec::new();
    for (i, record) in records.iter().enumerate() {
        for span in &record.spans {
            sequence_id.push(first + i as u64);
            doc_id.append_value(&span.doc_id);
            doc_offset.push(span.doc_offset);
            seq_offset.push(span.seq_offset);
            length.push(span.len);
        }
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(UInt64Array::from(sequence_id)),
        Arc::new(doc_id.finish()),
        Arc::new(UInt32Array::from(doc_offset)),
        Arc::new(UInt32Array::from(seq_offset)),
        Arc::new(UInt32Array::from(length)),
    ];
    RecordBatch::try_new(schema.clone(), columns).context("assemble a spans batch")
}

/// Spearman's rank correlation of `values` with their position; 0 for fewer
/// than two values or no spread. Ties get their average rank.
fn spearman(values: &[f64]) -> f64 {
    let n = values.len();
    if n < 2 {
        return 0.0;
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]));
    let mut ranks = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && values[order[j + 1]] == values[order[i]] {
            j += 1;
        }
        let average = (i + j) as f64 / 2.0;
        for &k in &order[i..=j] {
            ranks[k] = average;
        }
        i = j + 1;
    }
    // Pearson correlation of the ranks with positions 0..n.
    let mean = (n - 1) as f64 / 2.0;
    let (mut cov, mut var_r, mut var_p) = (0.0, 0.0, 0.0);
    for (p, &r) in ranks.iter().enumerate() {
        let (dp, dr) = (p as f64 - mean, r - mean);
        cov += dp * dr;
        var_p += dp * dp;
        var_r += dr * dr;
    }
    if var_r == 0.0 {
        0.0
    } else {
        cov / (var_p * var_r).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::spearman;

    fn check(values: &[f64], expected: f64) {
        let actual = spearman(values);
        assert!(
            (actual - expected).abs() < 1e-12,
            "spearman({values:?}): expected {expected}, got {actual}"
        );
    }

    #[test]
    fn spearman_known_values() {
        check(&[], 0.0);
        check(&[1.0], 0.0);
        check(&[1.0, 2.0, 3.0, 4.0], 1.0);
        check(&[4.0, 3.0, 2.0, 1.0], -1.0);
        check(&[5.0, 5.0, 5.0], 0.0);
        // Ranks 1, 3, 2, 4 against 1, 2, 3, 4: 1 − 6·2/(4·15) = 0.8.
        check(&[10.0, 30.0, 20.0, 40.0], 0.8);
    }
}
