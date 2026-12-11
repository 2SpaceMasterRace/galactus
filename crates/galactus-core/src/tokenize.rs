//! Train a byte-level BPE tokenizer on a deterministic sample of a run, then
//! encode every document with it (R6).
//!
//! Training and encoding use Hugging Face `tokenizers`, so `tokenizer.json`
//! loads unchanged in the Python and Rust libraries that trainers use. The
//! pre-tokenizer is Llama 3's: the GPT-4 split regex (numbers in runs of at
//! most three digits) followed by byte-level mapping, with no normalizer, so
//! every UTF-8 text encodes and decodes back to the same bytes.
//!
//! Which documents train and which measure is decided by `h = xxh3_64(doc_id)`
//! alone, so it does not depend on input order, batch size or threads:
//!
//! - **held out** when `h < held_out × 2^64`; these are measured for tokens
//!   per byte and never trained on;
//! - **sample**: the remaining documents with the smallest `h` whose texts
//!   total at most `sample_bytes`.
//!
//! The sample is chosen in one pass with a max-heap holding only the current
//! sample (about 130,000 entries of 16 bytes for 1 GiB of 8 KB documents), so
//! its memory does not grow with the corpus.

use std::collections::BinaryHeap;
use std::fmt;
use std::fs::File;
use std::io::Write;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::RecordBatch;
use arrow_array::builder::{ListBuilder, StringBuilder, UInt32Builder};
use arrow_schema::{DataType, Field, Schema};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tokenizers::decoders::DecoderWrapper;
use tokenizers::models::bpe::{BPE, BpeTrainer};
use tokenizers::models::{ModelWrapper, TrainerWrapper};
use tokenizers::normalizers::NormalizerWrapper;
use tokenizers::pre_tokenizers::PreTokenizerWrapper;
use tokenizers::pre_tokenizers::byte_level::ByteLevel;
use tokenizers::pre_tokenizers::sequence::Sequence;
use tokenizers::pre_tokenizers::split::{Split, SplitPattern};
use tokenizers::processors::PostProcessorWrapper;
use tokenizers::{AddedToken, SplitDelimiterBehavior, Tokenizer, TokenizerBuilder};
use xxhash_rust::xxh3::xxh3_64;

use crate::document_run::{DocumentRun, strings};
use crate::filter_stage::document_text;
use crate::ingest::{MAX_DECODED_BATCH_BYTES, PROGRESS_ROWS};
use crate::output::{Event, RunOutput, finish_parquet};

const STAGE: &str = "tokenize";
const TOKENIZER: &str = "tokenizer.json";
const TOKENS: &str = "tokens.parquet";
/// Ends each document in packing (R7). The only special token.
pub const END_OF_TEXT: &str = "<|endoftext|>";
/// Llama 3's pre-tokenizer split, the GPT-4 (`cl100k_base`) pattern.
pub const SPLIT_PATTERN: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";
/// 256 byte tokens plus [`END_OF_TEXT`].
const MIN_VOCAB_SIZE: usize = 257;
/// Bumped whenever the same options could produce different output.
const SEMANTICS_VERSION: &str = "1";

/// Configuration for a tokenize run.
#[derive(Clone, Debug, Serialize)]
pub struct TokenizeOptions {
    /// Vocabulary size, [`END_OF_TEXT`] included; at least 257.
    pub vocab_size: NonZeroUsize,
    /// Most text bytes to train on.
    pub sample_bytes: NonZeroU64,
    /// Fraction of documents, by `doc_id` hash, kept out of training and
    /// measured for tokens per byte. Strictly between 0 and 1.
    pub held_out: f64,
    /// Encode with this `tokenizer.json` instead of training one.
    pub tokenizer: Option<PathBuf>,
    /// Worker threads. `None` uses every core. Results do not depend on it.
    pub threads: Option<NonZeroUsize>,
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
}

impl Default for TokenizeOptions {
    fn default() -> Self {
        Self {
            // Llama 2's size. Each doubling buys fewer tokens per byte for a
            // larger embedding table; the R6 demo measures 32K, 64K and 128K.
            vocab_size: NonZeroUsize::new(32_768).unwrap(),
            // 1 GiB of text. On raw Common Crawl at 32K this peaked at a 5.9 GB
            // RSS and a 10.6 GB memory footprint, over the 8 GB laptop budget;
            // lower it there (see demos/06-tokenize).
            sample_bytes: NonZeroU64::new(1 << 30).unwrap(),
            // 5,853 documents of the 590,898 in the R5 demo run.
            held_out: 0.01,
            tokenizer: None,
            threads: None,
            batch_rows: NonZeroUsize::new(256).unwrap(),
        }
    }
}

/// The step a tokenize run is in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenizePhase {
    /// Reading `doc_id` hashes and text sizes to choose the sample.
    Sample,
    /// Feeding the sample to the trainer, then merging.
    Train,
    /// Encoding every document.
    Encode,
}

/// Rows done in the current phase.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct TokenizeProgress {
    /// Current phase.
    pub phase: TokenizePhase,
    /// Rows the phase will read.
    pub rows_total: u64,
    /// Rows read so far in the phase.
    pub rows_done: u64,
}

/// Counts, measurements and time for a completed tokenize run.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TokenizeStats {
    /// Documents encoded, every input row.
    pub documents: u64,
    /// UTF-8 text bytes encoded.
    pub text_bytes: u64,
    /// Tokens written.
    pub tokens: u64,
    /// Tokens in the longest document.
    pub max_document_tokens: u64,
    /// Vocabulary size, [`END_OF_TEXT`] included.
    pub vocab_size: u64,
    /// Vocabulary entries never emitted for any document. A merge consumed
    /// by later merges leaves such an entry; its embedding never trains.
    pub unused_tokens: u64,
    /// False when an existing `tokenizer.json` was used.
    pub trained: bool,
    /// Documents in the training sample.
    pub sample_documents: u64,
    /// Text bytes in the training sample.
    pub sample_bytes: u64,
    /// Largest `doc_id` hash in the sample; with the held-out bound this
    /// reproduces the sample outside Galactus.
    pub sample_max_hash: Option<u64>,
    /// Documents with `xxh3_64(doc_id)` below this were held out.
    pub held_out_below: u64,
    /// Documents held out.
    pub held_out_documents: u64,
    /// Text bytes held out.
    pub held_out_bytes: u64,
    /// Tokens for the held-out documents.
    pub held_out_tokens: u64,
    /// `held_out_tokens / held_out_bytes`; lower compresses better.
    pub held_out_tokens_per_byte: f64,
    /// Held-out documents whose decoded tokens differ from their text. Zero
    /// for any byte-level tokenizer; anything else is a bug.
    pub round_trip_failures: u64,
    /// Bytes in `tokens.parquet`.
    pub tokens_bytes: u64,
    /// Time choosing the sample.
    pub sample_seconds: f64,
    /// Time training, 0 with an existing tokenizer.
    pub train_seconds: f64,
    /// Time encoding and writing.
    pub encode_seconds: f64,
    /// Time through publishing the run.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

/// Why a tokenize run could not complete.
#[derive(Debug)]
pub enum TokenizeError {
    /// The input run, a document, or an option needs correction.
    Input(anyhow::Error),
    /// The `tokenizer` file cannot be read or is not a usable tokenizer.
    Tokenizer(anyhow::Error),
    /// Training, encoding, or writing and publishing the run failed. The
    /// directory has no manifest; retrying writes a fresh run.
    Run(anyhow::Error),
}

impl fmt::Display for TokenizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("invalid or unreadable tokenize input"),
            Self::Tokenizer(_) => f.write_str("unusable --tokenizer file"),
            Self::Run(_) => f.write_str("tokenize run failed"),
        }
    }
}

impl std::error::Error for TokenizeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) | Self::Tokenizer(error) | Self::Run(error) => Some(error.as_ref()),
        }
    }
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    tokenizer: &'static str,
    tokens: &'static str,
    rows: u64,
    tokenizer_sha256: &'a str,
    options: &'a TokenizeOptions,
}

/// `tokenizers` errors are boxed trait objects; keep the message and chain.
fn hf(error: tokenizers::Error) -> anyhow::Error {
    anyhow::anyhow!(error)
}

/// Train a byte-level BPE tokenizer on a sample of `input` (or load
/// `options.tokenizer`), encode every document, and write a fresh run under
/// `destination` holding `tokenizer.json` and `tokens.parquet` (`doc_id`,
/// `tokens`) in input order. Documents are encoded without [`END_OF_TEXT`];
/// packing adds it.
///
/// Output does not depend on `threads` or `batch_rows`.
///
/// # Errors
///
/// [`TokenizeError::Input`] for the input run, its rows or the options;
/// [`TokenizeError::Tokenizer`] for an unreadable `options.tokenizer`; and
/// [`TokenizeError::Run`] for training, encoding or publication. Retrying
/// after fixing the cause writes a fresh run; an incomplete directory has no
/// manifest.
pub fn tokenize(
    input: &Path,
    destination: &Path,
    options: TokenizeOptions,
    mut on_progress: impl FnMut(TokenizeProgress),
) -> Result<(PathBuf, TokenizeStats), TokenizeError> {
    let start = Instant::now();
    validate(&options).map_err(TokenizeError::Input)?;
    let input = DocumentRun::open(input).map_err(TokenizeError::Input)?;
    let provided = options
        .tokenizer
        .as_deref()
        .map(|path| -> Result<(Vec<u8>, Tokenizer)> {
            let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
            let tokenizer = Tokenizer::from_bytes(&bytes)
                .map_err(hf)
                .with_context(|| format!("parse {}", path.display()))?;
            Ok((bytes, tokenizer))
        })
        .transpose()
        .map_err(TokenizeError::Tokenizer)?;

    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| -> Result<String> {
            let documents = crate::cache::documents_fingerprint(&input.path)?;
            let held_out = options.held_out.to_string();
            let model = match &provided {
                Some((bytes, _)) => format!("file:{}", sha256_hex(bytes)),
                None => format!("train:{}:{}", options.vocab_size, options.sample_bytes),
            };
            Ok(crate::cache::fingerprint(&[
                STAGE,
                SEMANTICS_VERSION,
                &documents,
                &model,
                &held_out,
            ]))
        })
        .transpose()
        .map_err(TokenizeError::Input)?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<TokenizeStats>(root, key)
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
        on_progress(TokenizeProgress {
            phase: TokenizePhase::Encode,
            rows_total: stats.documents,
            rows_done: stats.documents,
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
        .map_err(TokenizeError::Run)?;
    let mut output = RunOutput::create_in(destination).map_err(TokenizeError::Run)?;
    let result = run(
        &input,
        &options,
        provided,
        &pool,
        &mut output,
        start,
        &mut on_progress,
    );
    let (stats, tokenizer_sha256) = match result {
        Ok(done) => done,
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
        tokens: TOKENS,
        rows: stats.documents,
        tokenizer_sha256: &tokenizer_sha256,
        options: &options,
    };
    output
        .publish(&stats, &manifest)
        .map_err(TokenizeError::Run)?;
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

fn validate(options: &TokenizeOptions) -> Result<()> {
    ensure!(
        options.held_out.is_finite() && options.held_out > 0.0 && options.held_out < 1.0,
        "held-out fraction must be strictly between 0 and 1, got {}",
        options.held_out
    );
    ensure!(
        options.tokenizer.is_some() || options.vocab_size.get() >= MIN_VOCAB_SIZE,
        "vocabulary size must be at least {MIN_VOCAB_SIZE} (256 bytes and {END_OF_TEXT}), got {}",
        options.vocab_size
    );
    ensure!(
        options.batch_rows.get() <= crate::ingest::MAX_BATCH_ROWS,
        "batch rows must be at most {}",
        crate::ingest::MAX_BATCH_ROWS
    );
    Ok(())
}

/// Documents with a `doc_id` hash below this are held out.
fn held_out_below(fraction: f64) -> u64 {
    // Truncates like Python's int(fraction * 2**64), for reproduction.
    (fraction * 2f64.powi(64)) as u64
}

/// The training sample: the smallest hashes at or above `low` whose sizes
/// total at most `budget`.
///
/// The heap always holds the longest prefix, in hash order, of the documents
/// seen so far that fits the budget. `bound` is the smallest hash ever
/// evicted; a later document at or above it cannot join without breaking
/// the prefix, since the evicted one would come first.
struct Sample {
    budget: u64,
    low: u64,
    heap: BinaryHeap<(u64, u64)>,
    bytes: u64,
    bound: u64,
}

impl Sample {
    fn new(low: u64, budget: u64) -> Self {
        Self {
            budget,
            low,
            heap: BinaryHeap::new(),
            bytes: 0,
            bound: u64::MAX,
        }
    }

    fn offer(&mut self, hash: u64, len: u64) {
        if hash < self.low || hash >= self.bound {
            return;
        }
        self.heap.push((hash, len));
        self.bytes += len;
        while self.bytes > self.budget {
            let (evicted, evicted_len) = self.heap.pop().expect("bytes > 0 implies entries");
            self.bytes -= evicted_len;
            self.bound = self.bound.min(evicted);
        }
    }

    /// Largest hash in the sample, or `None` when nothing fits.
    fn max_hash(&self) -> Option<u64> {
        self.heap.peek().map(|&(hash, _)| hash)
    }
}

fn run(
    input: &DocumentRun,
    options: &TokenizeOptions,
    provided: Option<(Vec<u8>, Tokenizer)>,
    pool: &rayon::ThreadPool,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(TokenizeProgress),
) -> Result<(TokenizeStats, String), TokenizeError> {
    let held_below = held_out_below(options.held_out);
    let mut progress = TokenizeProgress {
        phase: TokenizePhase::Sample,
        rows_total: input.rows,
        rows_done: 0,
    };
    output
        .event(STAGE, start, Event::Started(progress))
        .map_err(TokenizeError::Run)?;

    let phase_start = Instant::now();
    let (tokenizer_json, mut tokenizer, sample) = match provided {
        Some((bytes, tokenizer)) => (bytes, tokenizer, None),
        None => {
            on_progress(progress);
            let mut sample = Sample::new(held_below, options.sample_bytes.get());
            for batch in input
                .columns(&["doc_id", "text"], options.batch_rows, 0, input.rows)
                .map_err(TokenizeError::Input)?
            {
                let batch = checked(batch, progress.rows_done).map_err(TokenizeError::Input)?;
                let ids = strings(&batch, "doc_id").map_err(TokenizeError::Input)?;
                let text = strings(&batch, "text").map_err(TokenizeError::Input)?;
                for row in 0..batch.num_rows() {
                    let position = progress.rows_done + row as u64;
                    let value =
                        document_text(text, ids, row, position).map_err(TokenizeError::Input)?;
                    sample.offer(xxh3_64(ids.value(row).as_bytes()), value.len() as u64);
                }
                progress.rows_done += batch.num_rows() as u64;
                on_progress(progress);
            }
            let sample_seconds = phase_start.elapsed().as_secs_f64();
            let tokenizer = train(input, options, &sample, pool, output, start, on_progress)?;
            let json = tokenizer
                .to_string(true)
                .map_err(hf)
                .context("serialize tokenizer.json")
                .map_err(TokenizeError::Run)?;
            (
                json.into_bytes(),
                tokenizer,
                Some((sample, sample_seconds, phase_start.elapsed().as_secs_f64())),
            )
        }
    };
    let tokenizer_sha256 = sha256_hex(&tokenizer_json);
    output
        .write_file(TOKENIZER, &tokenizer_json)
        .map_err(TokenizeError::Run)?;
    let (sample_documents, sample_bytes, sample_max_hash, sample_seconds, train_seconds) =
        match &sample {
            Some((sample, sample_seconds, through_train)) => (
                sample.heap.len() as u64,
                sample.bytes,
                sample.max_hash(),
                *sample_seconds,
                through_train - sample_seconds,
            ),
            None => (0, 0, None, 0.0, 0.0),
        };

    // Text that spells the end-of-text marker is text: encode its bytes, so
    // a web page cannot forge a document boundary.
    tokenizer.set_encode_special_tokens(true);
    let encode_start = Instant::now();
    let encoded = encode(input, options, &tokenizer, pool, output, start, on_progress)?;
    let stats = TokenizeStats {
        documents: encoded.documents,
        text_bytes: encoded.text_bytes,
        tokens: encoded.tokens,
        max_document_tokens: encoded.max_document_tokens,
        vocab_size: tokenizer.get_vocab_size(true) as u64,
        unused_tokens: encoded.unused_tokens,
        trained: sample.is_some(),
        sample_documents,
        sample_bytes,
        sample_max_hash,
        held_out_below: held_below,
        held_out_documents: encoded.held_out_documents,
        held_out_bytes: encoded.held_out_bytes,
        held_out_tokens: encoded.held_out_tokens,
        held_out_tokens_per_byte: if encoded.held_out_bytes == 0 {
            0.0
        } else {
            encoded.held_out_tokens as f64 / encoded.held_out_bytes as f64
        },
        round_trip_failures: encoded.round_trip_failures,
        tokens_bytes: encoded.tokens_bytes,
        sample_seconds,
        train_seconds,
        encode_seconds: encode_start.elapsed().as_secs_f64(),
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    output
        .event(STAGE, start, Event::Finished(&stats))
        .map_err(TokenizeError::Run)?;
    Ok((stats, tokenizer_sha256))
}

/// An empty BPE model behind Llama 3's pre-tokenizer and a byte-level decoder.
fn untrained() -> Result<Tokenizer> {
    let split = Split::new(
        SplitPattern::Regex(SPLIT_PATTERN.to_owned()),
        SplitDelimiterBehavior::Isolated,
        false,
    )
    .map_err(hf)
    .context("compile the split pattern")?;
    let pre_tokenizer = Sequence::new(vec![
        PreTokenizerWrapper::Split(split),
        // The split already ran; map bytes only (no prefix space, no regex).
        PreTokenizerWrapper::ByteLevel(ByteLevel::new(false, true, false)),
    ]);
    let tokenizer = TokenizerBuilder::<
        ModelWrapper,
        NormalizerWrapper,
        PreTokenizerWrapper,
        PostProcessorWrapper,
        DecoderWrapper,
    >::new()
    .with_model(BPE::default().into())
    .with_normalizer(None)
    .with_pre_tokenizer(Some(PreTokenizerWrapper::Sequence(pre_tokenizer)))
    .with_post_processor(None)
    .with_decoder(Some(DecoderWrapper::ByteLevel(ByteLevel::default())))
    .build()
    .map_err(hf)
    .context("assemble the tokenizer")?;
    Ok(tokenizer.into())
}

fn train(
    input: &DocumentRun,
    options: &TokenizeOptions,
    sample: &Sample,
    pool: &rayon::ThreadPool,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(TokenizeProgress),
) -> Result<Tokenizer, TokenizeError> {
    let mut progress = TokenizeProgress {
        phase: TokenizePhase::Train,
        rows_total: input.rows,
        rows_done: 0,
    };
    on_progress(progress);
    output
        .event(STAGE, start, Event::Progress(progress))
        .map_err(TokenizeError::Run)?;
    let Some(max_hash) = sample.max_hash() else {
        return Err(TokenizeError::Input(anyhow::anyhow!(
            "no document fits the training sample of {} bytes outside the held-out set",
            options.sample_bytes
        )));
    };
    let low = held_out_below(options.held_out);
    let mut tokenizer = untrained().map_err(TokenizeError::Run)?;
    let trainer = BpeTrainer::builder()
        .vocab_size(options.vocab_size.get())
        .min_frequency(0)
        .show_progress(false)
        .special_tokens(vec![AddedToken::from(END_OF_TEXT, true)])
        .initial_alphabet(ByteLevel::alphabet().into_iter().collect())
        .build();
    let mut trainer = TrainerWrapper::BpeTrainer(trainer);

    // The trainer pulls texts from worker threads; the reader stays on
    // whichever thread asks next. Errors stop the feed and surface after.
    let rows_read = AtomicU64::new(0);
    let mut failure: Option<anyhow::Error> = None;
    let reader = input
        .columns(&["doc_id", "text"], options.batch_rows, 0, input.rows)
        .map_err(TokenizeError::Input)?;
    let texts = SampleTexts {
        reader,
        low,
        high: max_hash,
        rows_read: &rows_read,
        failure: &mut failure,
        pending: Vec::new(),
    };
    let trained = pool.install(|| tokenizer.train(&mut trainer, texts).map(|_| ()));
    if let Some(error) = failure {
        return Err(TokenizeError::Input(error));
    }
    trained
        .map_err(hf)
        .context("train BPE")
        .map_err(TokenizeError::Run)?;
    progress.rows_done = rows_read.load(Ordering::Relaxed);
    on_progress(progress);
    Ok(tokenizer)
}

/// Streams sample texts out of the reader, one batch at a time.
struct SampleTexts<'a> {
    reader: parquet::arrow::arrow_reader::ParquetRecordBatchReader,
    low: u64,
    high: u64,
    rows_read: &'a AtomicU64,
    failure: &'a mut Option<anyhow::Error>,
    pending: Vec<String>,
}

impl Iterator for SampleTexts<'_> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        loop {
            if let Some(text) = self.pending.pop() {
                return Some(text);
            }
            if self.failure.is_some() {
                return None;
            }
            let first = self.rows_read.load(Ordering::Relaxed);
            let batch = match checked(self.reader.next()?, first) {
                Ok(batch) => batch,
                Err(error) => {
                    *self.failure = Some(error);
                    return None;
                }
            };
            let selected = (|| -> Result<Vec<String>> {
                let ids = strings(&batch, "doc_id")?;
                let text = strings(&batch, "text")?;
                let mut out = Vec::new();
                for row in 0..batch.num_rows() {
                    let value = document_text(text, ids, row, first + row as u64)?;
                    let hash = xxh3_64(ids.value(row).as_bytes());
                    if (self.low..=self.high).contains(&hash) {
                        out.push(value.to_owned());
                    }
                }
                // Popped from the back; order does not change the counts.
                Ok(out)
            })();
            self.rows_read
                .fetch_add(batch.num_rows() as u64, Ordering::Relaxed);
            match selected {
                Ok(texts) => self.pending = texts,
                Err(error) => {
                    *self.failure = Some(error);
                    return None;
                }
            }
        }
    }
}

fn checked(
    batch: Result<RecordBatch, arrow_schema::ArrowError>,
    first_row: u64,
) -> Result<RecordBatch> {
    let batch = batch.with_context(|| format!("read document row {first_row}"))?;
    ensure!(
        batch.get_array_memory_size() <= MAX_DECODED_BATCH_BYTES,
        "decoded batch exceeds {MAX_DECODED_BATCH_BYTES} bytes; reduce --batch-rows"
    );
    Ok(batch)
}

struct Encoded {
    documents: u64,
    text_bytes: u64,
    tokens: u64,
    max_document_tokens: u64,
    unused_tokens: u64,
    held_out_documents: u64,
    held_out_bytes: u64,
    held_out_tokens: u64,
    round_trip_failures: u64,
    tokens_bytes: u64,
}

/// One document's tokens and, if held out, whether they decode back.
struct Document {
    ids: Vec<u32>,
    held_out: bool,
    round_trip: bool,
}

fn encode(
    input: &DocumentRun,
    options: &TokenizeOptions,
    tokenizer: &Tokenizer,
    pool: &rayon::ThreadPool,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(TokenizeProgress),
) -> Result<Encoded, TokenizeError> {
    let held_below = held_out_below(options.held_out);
    let mut progress = TokenizeProgress {
        phase: TokenizePhase::Encode,
        rows_total: input.rows,
        rows_done: 0,
    };
    on_progress(progress);
    output
        .event(STAGE, start, Event::Progress(progress))
        .map_err(TokenizeError::Run)?;
    let vocab = tokenizer.get_vocab_size(true);
    let schema = Arc::new(Schema::new(vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new(
            "tokens",
            DataType::List(Arc::new(Field::new("item", DataType::UInt32, false))),
            false,
        ),
    ]));
    let mut writer = output
        .writer(TOKENS, schema.clone())
        .map_err(TokenizeError::Run)?;
    let mut emitted = vec![false; vocab];
    let mut encoded = Encoded {
        documents: 0,
        text_bytes: 0,
        tokens: 0,
        max_document_tokens: 0,
        unused_tokens: 0,
        held_out_documents: 0,
        held_out_bytes: 0,
        held_out_tokens: 0,
        round_trip_failures: 0,
        tokens_bytes: 0,
    };
    let mut last_event = 0;
    for batch in input
        .columns(&["doc_id", "text"], options.batch_rows, 0, input.rows)
        .map_err(TokenizeError::Input)?
    {
        let first = progress.rows_done;
        let batch = checked(batch, first).map_err(TokenizeError::Input)?;
        let ids = strings(&batch, "doc_id").map_err(TokenizeError::Input)?;
        let text = strings(&batch, "text").map_err(TokenizeError::Input)?;
        let documents: Vec<Document> = pool.install(|| {
            (0..batch.num_rows())
                .into_par_iter()
                .map(|row| -> Result<Document, TokenizeError> {
                    let value = document_text(text, ids, row, first + row as u64)
                        .map_err(TokenizeError::Input)?;
                    let encoding = tokenizer
                        .encode_fast(value, false)
                        .map_err(hf)
                        .with_context(|| format!("encode document row {}", first + row as u64))
                        .map_err(TokenizeError::Run)?;
                    let token_ids = encoding.get_ids().to_vec();
                    let held_out = xxh3_64(ids.value(row).as_bytes()) < held_below;
                    let round_trip = !held_out
                        || tokenizer
                            .decode(&token_ids, false)
                            .is_ok_and(|decoded| decoded == value);
                    Ok(Document {
                        ids: token_ids,
                        held_out,
                        round_trip,
                    })
                })
                .collect::<Result<_, _>>()
        })?;

        let mut doc_ids = StringBuilder::new();
        let mut tokens = ListBuilder::new(UInt32Builder::new()).with_field(Field::new(
            "item",
            DataType::UInt32,
            false,
        ));
        for (row, document) in documents.iter().enumerate() {
            let bytes = text.value(row).len() as u64;
            let count = document.ids.len() as u64;
            encoded.documents += 1;
            encoded.text_bytes += bytes;
            encoded.tokens += count;
            encoded.max_document_tokens = encoded.max_document_tokens.max(count);
            if document.held_out {
                encoded.held_out_documents += 1;
                encoded.held_out_bytes += bytes;
                encoded.held_out_tokens += count;
                encoded.round_trip_failures += u64::from(!document.round_trip);
            }
            for &id in &document.ids {
                if let Some(seen) = emitted.get_mut(id as usize) {
                    *seen = true;
                }
            }
            doc_ids.append_value(ids.value(row));
            tokens.values().append_slice(&document.ids);
            tokens.append(true);
        }
        let out = RecordBatch::try_new(
            schema.clone(),
            vec![Arc::new(doc_ids.finish()), Arc::new(tokens.finish())],
        )
        .context("assemble a tokens batch")
        .map_err(TokenizeError::Run)?;
        writer
            .write(&out)
            .context("write tokens.parquet")
            .map_err(TokenizeError::Run)?;
        progress.rows_done += batch.num_rows() as u64;
        on_progress(progress);
        if progress.rows_done - last_event >= PROGRESS_ROWS {
            output
                .event(STAGE, start, Event::Progress(progress))
                .map_err(TokenizeError::Run)?;
            last_event = progress.rows_done;
        }
    }
    input
        .check_rows(progress.rows_done)
        .map_err(TokenizeError::Input)?;
    encoded.unused_tokens = emitted.iter().filter(|&&seen| !seen).count() as u64;
    encoded.tokens_bytes = finish_parquet(writer, TOKENS).map_err(TokenizeError::Run)?;
    Ok(encoded)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl RunOutput {
    /// Write a small file into the run and sync it.
    pub(crate) fn write_file(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let path = self.path().join(name);
        let mut file =
            File::create_new(&path).with_context(|| format!("create {}", path.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("write {}", path.display()))?;
        file.sync_all()
            .with_context(|| format!("sync {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample against brute force: sort by hash, take the longest prefix
    /// that fits.
    fn brute_force(items: &[(u64, u64)], low: u64, budget: u64) -> Vec<u64> {
        let mut sorted: Vec<_> = items.iter().filter(|(h, _)| *h >= low).copied().collect();
        sorted.sort_unstable();
        let mut total = 0;
        let mut out = Vec::new();
        for (hash, len) in sorted {
            if total + len > budget {
                break;
            }
            total += len;
            out.push(hash);
        }
        out
    }

    fn check(items: &[(u64, u64)], low: u64, budget: u64) {
        let mut sample = Sample::new(low, budget);
        for &(hash, len) in items {
            sample.offer(hash, len);
        }
        let mut actual: Vec<u64> = sample.heap.iter().map(|&(hash, _)| hash).collect();
        actual.sort_unstable();
        let expected = brute_force(items, low, budget);
        assert_eq!(
            actual, expected,
            "items {items:?}, low {low}, budget {budget}: expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn sample_is_the_hash_prefix_that_fits() {
        check(&[], 0, 10);
        check(&[(5, 3)], 0, 10);
        check(&[(5, 11)], 0, 10);
        check(&[(5, 3)], 6, 10);
        // A later small document must not jump an evicted smaller hash.
        check(&[(1, 6), (3, 6), (9, 1)], 0, 10);
        check(&[(9, 1), (3, 6), (1, 6)], 0, 10);
        check(&[(2, 4), (1, 4), (3, 4), (0, 4)], 0, 10);
    }

    proptest::proptest! {
        #[test]
        fn sample_matches_brute_force(
            // Distinct hashes, as distinct doc_ids give in practice.
            items in proptest::collection::btree_map(0..64_u64, 0..20_u64, 0..24),
            order in proptest::collection::vec(proptest::num::usize::ANY, 0..24),
            low in 0..64_u64,
            budget in 0..80_u64,
        ) {
            let mut items: Vec<(u64, u64)> = items.into_iter().collect();
            // Any arrival order gives the same sample.
            for (i, &swap) in order.iter().enumerate() {
                if !items.is_empty() {
                    let len = items.len();
                    items.swap(i % len, swap % len);
                }
            }
            check(&items, low, budget);
        }
    }

    #[test]
    fn held_out_bound_matches_python_truncation() {
        // int(0.01 * 2**64) in Python.
        assert_eq!(held_out_below(0.01), 184_467_440_737_095_520);
        assert_eq!(held_out_below(0.5), 1 << 63);
    }
}
