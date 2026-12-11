use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{BinaryBuilder, BooleanBuilder, StringBuilder, UInt64Builder};
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use flate2::read::MultiGzDecoder;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::output::{DOCUMENTS, Event, RunOutput, finish_parquet};
use crate::warc::{Member, MemberReader, MultipleRecords, Record, WarcReader};

pub(crate) const MAX_BATCH_ROWS: usize = 4_096;
pub(crate) const MAX_DECODED_BATCH_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const PROGRESS_ROWS: u64 = 8_192;

const SOURCE_COLUMNS: [(&str, DataType, bool); 9] = [
    ("text", DataType::Utf8, false),
    ("id", DataType::Utf8, false),
    ("dump", DataType::Utf8, true),
    ("url", DataType::Utf8, true),
    ("date", DataType::Utf8, true),
    ("file_path", DataType::Utf8, true),
    ("language", DataType::Utf8, true),
    ("language_score", DataType::Float64, true),
    ("token_count", DataType::Int64, true),
];

/// Controls how many rows the local reader decodes and processes.
#[derive(Clone, Copy, Debug)]
pub struct IngestOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// Process only this many leading rows across all inputs. `None` processes them all.
    pub limit: Option<usize>,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
            limit: None,
        }
    }
}

/// Counts reported at the start and after each successfully written batch.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct IngestProgress {
    /// Rows written so far.
    pub rows_written: u64,
    /// Rows selected for this run, after applying the limit.
    pub rows_total: u64,
    /// UTF-8 text bytes written so far.
    pub text_bytes: u64,
}

/// Timings and counts for a committed ingest run.
#[derive(Debug, Deserialize, Serialize)]
pub struct IngestStats {
    /// SHA-256 of the input file, or of the concatenated hex digests of multiple inputs in order.
    pub input_sha256: String,
    /// Total size of the input files on disk.
    pub input_bytes: u64,
    /// Rows in all input files before applying the limit.
    pub input_rows: u64,
    /// Rows written to `documents.parquet`.
    pub rows_written: u64,
    /// Sum of the UTF-8 text lengths of the written rows.
    pub text_bytes: u64,
    /// Size of `documents.parquet` including its footer.
    pub output_bytes: u64,
    /// Time spent hashing the complete source files and reading their footers.
    pub checksum_seconds: f64,
    /// Time from opening the Parquet reader through syncing the output Parquet.
    pub ingest_seconds: f64,
    /// Written rows per ingest second, excluding the source checksum pass.
    pub rows_per_second: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

/// Convert one immutable input file into a local Galactus artifact.
///
/// The format comes from the file name. `.parquet` must have exactly the nine
/// FineWeb columns, with non-null `text` and `id`; column order does not matter.
/// `.warc.wet.gz` (Common Crawl WET) gives one row per `conversion` record:
/// `text`, `id`, `url`, `date`, `language`, and `text_exact` (whether the text
/// equals the record block byte for byte). `.warc.gz` (Common Crawl WARC)
/// gives one row per HTTP `response` record: the captured payload as `body`,
/// its `content_type`, `id`, `url` and `date`. Payloads keep their content
/// encoding; turning HTML into text is extraction, a later stage. Both gzip
/// formats include `record_offset` and `record_length`, the compressed byte
/// range of the record's gzip member when each record has its own. Output
/// preserves row order and adds `source_row` and `doc_id`
/// (`sha256:<input digest>:<source row>`). A prefix uses the same IDs as
/// a full run. Each call creates a new directory; only a directory containing
/// `manifest.json` represents a completed run. On error, partial files may
/// remain for diagnosis. The caller must keep the source file unchanged.
///
/// # Errors
///
/// Returns a contextual error on invalid options, unsupported input, or an
/// unsuccessful read or write. The batch byte check runs after decoding and is
/// not a process memory limit.
pub fn ingest(
    input: &Path,
    output: &Path,
    options: IngestOptions,
    mut on_progress: impl FnMut(IngestProgress),
) -> Result<IngestStats> {
    let start = Instant::now();
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "ingest",
                "3",
                &source_fingerprint(input)?,
                &options
                    .limit
                    .map_or_else(|| "all".to_owned(), |n| n.to_string()),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((entry, mut stats)) = crate::cache::hit_as::<IngestStats>(root, key)
    {
        crate::cache::materialize(&entry, output)?;
        stats.cached = true;
        stats.checksum_seconds = 0.0;
        stats.ingest_seconds = start.elapsed().as_secs_f64();
        stats.rows_per_second = 0.0;
        crate::cache::record(
            root,
            "ingest",
            key,
            true,
            &input.display().to_string(),
            output,
            stats.ingest_seconds,
        );
        on_progress(IngestProgress {
            rows_written: stats.rows_written,
            rows_total: stats.rows_written,
            text_bytes: stats.text_bytes,
        });
        return Ok(stats);
    }
    let (_, stats) = run(
        [input],
        options,
        || RunOutput::create(output),
        on_progress,
        &cache_root,
        &cache_key,
    )?;
    Ok(stats)
}

/// Ingest FineWeb shards in the supplied order into a fresh run directory under `destination`.
///
/// The returned path contains one Parquet artifact and a manifest listing the source shards.
/// Each row keeps the same ID and source ordinal it would have in a single-file run.
/// A row limit applies to the ordered inputs as a whole. Sources must remain immutable.
///
/// # Errors
///
/// Returns an error on empty inputs, repeated input content, invalid shards or options,
/// or an unsuccessful read or write. A failed run has no completion manifest.
pub fn ingest_shards(
    inputs: &[PathBuf],
    destination: &Path,
    options: IngestOptions,
    mut on_progress: impl FnMut(IngestProgress),
) -> Result<(PathBuf, IngestStats)> {
    let start = Instant::now();
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "ingest",
                "3",
                &inputs
                    .iter()
                    .map(|p| source_fingerprint(p))
                    .collect::<Result<Vec<_>>>()
                    .map(|hashes| hashes.join(","))?,
                &options
                    .limit
                    .map_or_else(|| "all".to_owned(), |n| n.to_string()),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<IngestStats>(root, key)
    {
        stats.cached = true;
        stats.checksum_seconds = 0.0;
        stats.ingest_seconds = start.elapsed().as_secs_f64();
        stats.rows_per_second = 0.0;
        crate::cache::record(
            root,
            "ingest",
            key,
            true,
            &inputs
                .first()
                .map_or_else(String::new, |p| p.display().to_string()),
            &path,
            stats.ingest_seconds,
        );
        on_progress(IngestProgress {
            rows_written: stats.rows_written,
            rows_total: stats.rows_written,
            text_bytes: stats.text_bytes,
        });
        return Ok((path, stats));
    }
    run(
        inputs.iter().map(PathBuf::as_path),
        options,
        || RunOutput::create_in(destination),
        on_progress,
        &cache_root,
        &cache_key,
    )
}

fn source_fingerprint(path: &Path) -> Result<String> {
    let path = std::path::absolute(path).with_context(|| format!("resolve {}", path.display()))?;
    let path_digest = hex_digest(Sha256::new_with_prefix(path.as_os_str().as_encoded_bytes()));
    let bytes = crate::cache::sha256_file(&path)?;
    Ok(crate::cache::fingerprint(&[&path_digest, &bytes]))
}

fn run<'a>(
    inputs: impl IntoIterator<Item = &'a Path>,
    options: IngestOptions,
    create_output: impl FnOnce() -> Result<RunOutput>,
    mut on_progress: impl FnMut(IngestProgress),
    cache_root: &Option<PathBuf>,
    cache_key: &Option<String>,
) -> Result<(PathBuf, IngestStats)> {
    ensure!(
        options.batch_rows.get() <= MAX_BATCH_ROWS,
        "batch rows must be at most {MAX_BATCH_ROWS}"
    );
    let checksum_start = Instant::now();
    let sources = inputs
        .into_iter()
        .map(Source::open)
        .collect::<Result<Vec<_>>>()?;
    let [first, ..] = sources.as_slice() else {
        anyhow::bail!("provide at least one input shard");
    };
    let mut seen = HashSet::new();
    for source in &sources {
        ensure!(
            source.schema() == first.schema(),
            "{} is {}, but {} is {}; ingest one format per run",
            source.path.display(),
            source.format,
            first.path.display(),
            first.format
        );
        ensure!(
            seen.insert(&source.sha256),
            "repeated input shard content: {}",
            source.path.display()
        );
    }
    let input_sha256 = if sources.len() == 1 {
        first.sha256.clone()
    } else {
        let mut hash = Sha256::new();
        for source in &sources {
            hash.update(source.sha256.as_bytes());
        }
        hex_digest(hash)
    };
    let input_rows = sources.iter().try_fold(0_u64, |total, source| {
        total
            .checked_add(source.rows)
            .context("total input rows exceed u64")
    })?;
    let input_bytes = sources.iter().try_fold(0_u64, |total, source| {
        total
            .checked_add(source.bytes)
            .context("total input bytes exceed u64")
    })?;
    let checksum_seconds = checksum_start.elapsed().as_secs_f64();
    let start = Instant::now();
    let rows_total = options
        .limit
        .map_or(input_rows, |limit| input_rows.min(limit as u64));
    let mut run = create_output()?;
    let mut progress = IngestProgress {
        rows_written: 0,
        rows_total,
        text_bytes: 0,
    };
    run.event("ingest", start, Event::Started(progress))?;
    on_progress(progress);
    let result = (|| {
        let mut writer = run.writer(DOCUMENTS, first.schema())?;
        let mut last_event_rows = 0;
        for source in &sources {
            let rows_before_shard = progress.rows_written;
            let rows = source.rows.min(rows_total - rows_before_shard);
            if rows == 0 {
                continue;
            }
            let doc_prefix = format!("sha256:{}:", source.sha256);
            for batch in source.batches(options.batch_rows, rows, &doc_prefix)? {
                let row = progress.rows_written - rows_before_shard;
                let (batch, text_bytes) = batch.with_context(|| {
                    format!("read {} at source row {row}", source.path.display())
                })?;
                writer.write(&batch).with_context(|| {
                    format!(
                        "write {} at source row {row} to {}",
                        source.path.display(),
                        run.path().display()
                    )
                })?;
                progress.rows_written += batch.num_rows() as u64;
                progress.text_bytes += text_bytes;
                on_progress(progress);
                if progress.rows_written - last_event_rows >= PROGRESS_ROWS {
                    run.event("ingest", start, Event::Progress(progress))?;
                    last_event_rows = progress.rows_written;
                }
            }
            ensure!(
                progress.rows_written - rows_before_shard == rows,
                "expected {rows} rows from {}, wrote {}",
                source.path.display(),
                progress.rows_written - rows_before_shard
            );
        }
        ensure!(
            progress.rows_written == rows_total,
            "expected {rows_total} rows, wrote {}",
            progress.rows_written
        );
        finish_parquet(writer, DOCUMENTS)
    })();
    let output_bytes = match result {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = run.event(
                "ingest",
                start,
                Event::<IngestProgress>::Failed {
                    message: format!("{error:#}"),
                },
            );
            return Err(error);
        }
    };

    let ingest_seconds = start.elapsed().as_secs_f64();
    let stats = IngestStats {
        input_sha256,
        input_bytes,
        input_rows,
        rows_written: progress.rows_written,
        text_bytes: progress.text_bytes,
        output_bytes,
        checksum_seconds,
        ingest_seconds,
        cached: false,
        rows_per_second: if ingest_seconds > 0.0 {
            progress.rows_written as f64 / ingest_seconds
        } else {
            0.0
        },
    };
    run.event("ingest", start, Event::Finished(progress))?;
    let path = run.path().to_owned();
    run.commit(&sources, options, &stats)?;
    if let (Some(root), Some(key)) = (cache_root, cache_key) {
        let _ = crate::cache::store(root, key, "ingest", &path);
        crate::cache::record(
            root,
            "ingest",
            key,
            false,
            &sources
                .first()
                .map_or_else(String::new, |s| s.path.display().to_string()),
            &path,
            stats.ingest_seconds,
        );
    }
    Ok((path, stats))
}

#[derive(Serialize)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    format: &'static str,
    sha256: String,
    rows: u64,
    bytes: u64,
    #[serde(skip)]
    seekable_records: bool,
    #[serde(skip)]
    kind: Kind,
}

/// What an input file holds, decided by its name.
enum Kind {
    FineWeb(Layout),
    Wet,
    Warc,
}

/// The input format, from the file name.
fn format_of(path: &Path) -> Result<&'static str> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name.ends_with(".warc.wet.gz") {
        Ok("wet")
    } else if name.ends_with(".warc.gz") {
        Ok("warc")
    } else if name.ends_with(".parquet") {
        Ok("fineweb")
    } else {
        anyhow::bail!(
            "{}: expected .parquet, .warc.wet.gz or .warc.gz",
            path.display()
        )
    }
}

impl Kind {
    /// Whether a WARC record becomes a row. Both passes use this, so the
    /// counted rows and the written rows agree.
    fn selects(&self, record: &Record) -> bool {
        match self {
            Self::FineWeb(_) => false,
            Self::Wet => record.warc_type == "conversion",
            Self::Warc => {
                record.warc_type == "response"
                    && record
                        .content_type
                        .as_deref()
                        .is_some_and(|t| t.starts_with("application/http"))
                    && record.http_payload().is_some()
            }
        }
    }
}

impl Source {
    fn open(path: &Path) -> Result<Self> {
        let format = format_of(path)?;
        let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let metadata = file
            .metadata()
            .with_context(|| format!("stat {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "{} is not a regular file",
            path.display()
        );
        let (kind, sha256, rows, seekable_records) = if format == "fineweb" {
            let sha256 = sha256(&mut file).with_context(|| format!("hash {}", path.display()))?;
            file.rewind()
                .with_context(|| format!("rewind {}", path.display()))?;
            let builder = ParquetRecordBatchReaderBuilder::try_new(file)
                .with_context(|| format!("read Parquet metadata from {}", path.display()))?;
            let rows = u64::try_from(builder.metadata().file_metadata().num_rows())
                .with_context(|| format!("negative Parquet row count in {}", path.display()))?;
            let layout = Layout::new(builder.schema())
                .with_context(|| format!("invalid FineWeb schema in {}", path.display()))?;
            (Kind::FineWeb(layout), sha256, rows, false)
        } else {
            let kind = if format == "wet" {
                Kind::Wet
            } else {
                Kind::Warc
            };
            // One pass hashes the compressed bytes and counts the selected
            // records, so the row total is known before writing starts.
            let (sha256, rows, seekable) = match count_warc(&mut file, &kind, true) {
                Err(error) if error.is::<MultipleRecords>() => {
                    file.rewind()
                        .with_context(|| format!("rewind {}", path.display()))?;
                    count_warc(&mut file, &kind, false)
                }
                result => result,
            }
            .with_context(|| format!("read {}", path.display()))?;
            (kind, sha256, rows, seekable)
        };
        Ok(Self {
            path: std::path::absolute(path)
                .with_context(|| format!("resolve {}", path.display()))?,
            format,
            sha256,
            rows,
            bytes: metadata.len(),
            seekable_records,
            kind,
        })
    }

    fn schema(&self) -> SchemaRef {
        match &self.kind {
            Kind::FineWeb(layout) => layout.schema.clone(),
            Kind::Wet => Arc::new(Schema::new(vec![
                Field::new("text", DataType::Utf8, false),
                Field::new("id", DataType::Utf8, false),
                Field::new("url", DataType::Utf8, true),
                Field::new("date", DataType::Utf8, true),
                Field::new("language", DataType::Utf8, true),
                Field::new("doc_id", DataType::Utf8, false),
                Field::new("source_row", DataType::UInt64, false),
                Field::new("record_offset", DataType::UInt64, true),
                Field::new("record_length", DataType::UInt64, true),
                Field::new("text_exact", DataType::Boolean, false),
            ])),
            Kind::Warc => Arc::new(Schema::new(vec![
                Field::new("body", DataType::Binary, false),
                Field::new("content_type", DataType::Utf8, true),
                Field::new("id", DataType::Utf8, false),
                Field::new("url", DataType::Utf8, true),
                Field::new("date", DataType::Utf8, true),
                Field::new("doc_id", DataType::Utf8, false),
                Field::new("source_row", DataType::UInt64, false),
                Field::new("record_offset", DataType::UInt64, true),
                Field::new("record_length", DataType::UInt64, true),
            ])),
        }
    }

    /// The first `rows` rows as batches with provenance, and their content bytes.
    fn batches<'s>(
        &'s self,
        batch_rows: NonZeroUsize,
        rows: u64,
        doc_prefix: &'s str,
    ) -> Result<Batches<'s>> {
        let file =
            File::open(&self.path).with_context(|| format!("open {}", self.path.display()))?;
        match &self.kind {
            Kind::FineWeb(layout) => {
                let context = || format!("build Parquet reader for {}", self.path.display());
                let mut builder = ParquetRecordBatchReaderBuilder::try_new(file)
                    .with_context(context)?
                    .with_batch_size(batch_rows.get());
                if rows < self.rows {
                    builder = builder
                        .with_limit(usize::try_from(rows).context("row limit exceeds usize")?);
                }
                let mut row = 0;
                Ok(Box::new(builder.build().with_context(context)?.map(
                    move |batch| {
                        let batch = batch?;
                        let first = row;
                        row += batch.num_rows() as u64;
                        layout.add_provenance(&batch, first, doc_prefix)
                    },
                )))
            }
            Kind::Wet | Kind::Warc => Ok(Box::new(WarcBatches {
                source: self,
                records: WarcInput::new(file, self.seekable_records),
                member: None,
                record: Record::default(),
                schema: self.schema(),
                batch_rows: batch_rows.get(),
                remaining: rows,
                row: 0,
                doc_prefix,
                pending: false,
            })),
        }
    }
}

/// Batches with provenance, each with its content bytes.
type Batches<'s> = Box<dyn Iterator<Item = Result<(RecordBatch, u64)>> + 's>;

/// Builds Arrow batches from the selected records of a WARC or WET file.
struct WarcBatches<'s> {
    source: &'s Source,
    records: WarcInput<File>,
    record: Record,
    /// Where `record` sits in the source file.
    member: Option<Member>,
    schema: SchemaRef,
    batch_rows: usize,
    remaining: u64,
    row: u64,
    doc_prefix: &'s str,
    /// The current record was read but did not fit the previous batch.
    pending: bool,
}

/// A WARC batch ends early once its content reaches this many bytes, so one
/// batch stays under `MAX_DECODED_BATCH_BYTES` even when every captured page
/// is near Common Crawl's 1 MiB truncation limit.
const BATCH_CONTENT_BYTES: u64 = MAX_DECODED_BATCH_BYTES as u64 / 2;

impl Iterator for WarcBatches<'_> {
    type Item = Result<(RecordBatch, u64)>;

    fn next(&mut self) -> Option<Self::Item> {
        (self.remaining > 0).then(|| self.next_batch())
    }
}

impl WarcBatches<'_> {
    fn next_batch(&mut self) -> Result<(RecordBatch, u64)> {
        let wet = matches!(self.source.kind, Kind::Wet);
        let size = self
            .batch_rows
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let mut text = StringBuilder::new();
        let mut body = BinaryBuilder::new();
        let mut content_types = StringBuilder::new();
        let mut ids = StringBuilder::new();
        let mut urls = StringBuilder::new();
        let mut dates = StringBuilder::new();
        let mut languages = StringBuilder::new();
        let mut doc_ids = StringBuilder::new();
        let mut source_rows = UInt64Builder::with_capacity(size);
        let mut offsets = UInt64Builder::with_capacity(size);
        let mut lengths = UInt64Builder::with_capacity(size);
        let mut exact = BooleanBuilder::with_capacity(size);
        let mut bytes = 0;
        let mut doc_id = String::new();
        let mut taken = 0;
        while taken < size {
            if !std::mem::take(&mut self.pending) {
                loop {
                    self.member = self.records.next_into(&mut self.record)?.with_context(|| {
                        format!(
                            "file ended before row {}; it changed after it was counted",
                            self.row
                        )
                    })?;
                    if self.source.kind.selects(&self.record) {
                        break;
                    }
                }
            }
            if taken > 0 && bytes + self.record.block.len() as u64 > BATCH_CONTENT_BYTES {
                self.pending = true;
                break;
            }
            taken += 1;
            let record = &self.record;
            if wet {
                let value = String::from_utf8_lossy(&record.block);
                ensure!(
                    value.len() <= MAX_TEXT_BYTES,
                    "text at source row {} exceeds {MAX_TEXT_BYTES} bytes",
                    self.row
                );
                bytes += value.len() as u64;
                // Borrowed means the block was valid UTF-8 and is the text
                // byte for byte, so text offsets are block offsets.
                exact.append_value(matches!(value, Cow::Borrowed(_)));
                text.append_value(value);
                languages.append_option(record.language.as_deref());
            } else {
                let (content_type, payload) = record
                    .http_payload()
                    .context("selected record has no HTTP payload")?;
                bytes += payload.len() as u64;
                body.append_value(payload);
                content_types.append_option(content_type);
            }
            ids.append_value(&record.record_id);
            urls.append_option(record.target_uri.as_deref());
            dates.append_option(record.date.as_deref());
            doc_id.clear();
            write!(doc_id, "{}{}", self.doc_prefix, self.row)?;
            doc_ids.append_value(&doc_id);
            source_rows.append_value(self.row);
            offsets.append_option(self.member.map(|m| m.offset));
            lengths.append_option(self.member.map(|m| m.length));
            self.row += 1;
        }
        self.remaining -= taken as u64;
        let mut columns: Vec<arrow_array::ArrayRef> = if wet {
            vec![Arc::new(text.finish())]
        } else {
            vec![Arc::new(body.finish()), Arc::new(content_types.finish())]
        };
        columns.extend([
            Arc::new(ids.finish()) as _,
            Arc::new(urls.finish()) as _,
            Arc::new(dates.finish()) as _,
        ]);
        if wet {
            columns.push(Arc::new(languages.finish()));
        }
        columns.push(Arc::new(doc_ids.finish()));
        columns.push(Arc::new(source_rows.finish()));
        columns.push(Arc::new(offsets.finish()));
        columns.push(Arc::new(lengths.finish()));
        if wet {
            columns.push(Arc::new(exact.finish()));
        }
        let batch = RecordBatch::try_new(self.schema.clone(), columns)?;
        ensure!(
            batch.get_array_memory_size() <= MAX_DECODED_BATCH_BYTES,
            "decoded batch exceeds {MAX_DECODED_BATCH_BYTES} bytes; reduce --batch-rows"
        );
        Ok((batch, bytes))
    }
}

/// Reads records with locators when the gzip layout allows it.
enum WarcInput<R: Read> {
    Members(MemberReader<BufReader<R>>),
    Stream(Box<WarcReader<BufReader<MultiGzDecoder<R>>>>),
}

impl<R: Read> WarcInput<R> {
    fn new(input: R, seekable: bool) -> Self {
        if seekable {
            Self::Members(MemberReader::new(BufReader::with_capacity(
                256 * 1024,
                input,
            )))
        } else {
            Self::Stream(Box::new(WarcReader::new(BufReader::with_capacity(
                256 * 1024,
                MultiGzDecoder::new(input),
            ))))
        }
    }

    /// None ends the file; Some(None) is a record without its own member.
    fn next_into(&mut self, record: &mut Record) -> Result<Option<Option<Member>>> {
        match self {
            Self::Members(reader) => Ok(reader.next_into(record)?.map(Some)),
            Self::Stream(reader) => Ok(reader.next_into(record)?.then_some(None)),
        }
    }
}

fn count_warc(file: &mut File, kind: &Kind, seekable: bool) -> Result<(String, u64, bool)> {
    let mut hashing = Hashing {
        inner: file,
        hash: Sha256::new(),
    };
    let mut records = WarcInput::new(&mut hashing, seekable);
    let mut record = Record::default();
    let mut rows = 0;
    while records.next_into(&mut record)?.is_some() {
        rows += u64::from(kind.selects(&record));
    }
    io::copy(&mut hashing, &mut io::sink())?;
    Ok((hex_digest(hashing.hash), rows, seekable))
}

/// Hashes every byte read through it.
struct Hashing<'f> {
    inner: &'f mut File,
    hash: Sha256,
}

impl Read for Hashing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.hash.update(&buf[..read]);
        Ok(read)
    }
}

fn sha256(file: &mut File) -> Result<String> {
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hash = Sha256::new();
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        hash.update(bytes);
        let size = bytes.len();
        reader.consume(size);
    }
    Ok(hex_digest(hash))
}

fn hex_digest(hash: Sha256) -> String {
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}").expect("formatting into a String cannot fail");
    }
    hex
}

struct Layout {
    schema: SchemaRef,
    source_indices: [usize; SOURCE_COLUMNS.len()],
}

#[deny(clippy::unwrap_used, clippy::expect_used)]
impl Layout {
    fn new(input: &Schema) -> Result<Self> {
        let mut source_indices = [0; SOURCE_COLUMNS.len()];
        let mut fields = Vec::with_capacity(SOURCE_COLUMNS.len() + 2);
        for (slot, (name, kind, nullable)) in source_indices.iter_mut().zip(SOURCE_COLUMNS) {
            *slot = input
                .index_of(name)
                .with_context(|| format!("missing column {name:?}"))?;
            let field = input.field(*slot);
            ensure!(
                field.data_type() == &kind,
                "column {name:?} has type {}, expected {kind}",
                field.data_type()
            );
            fields.push(Field::new(name, kind, nullable));
        }
        ensure!(
            input.fields().len() == SOURCE_COLUMNS.len(),
            "expected the nine FineWeb columns; got {} columns",
            input.fields().len()
        );
        fields.push(Field::new("doc_id", DataType::Utf8, false));
        fields.push(Field::new("source_row", DataType::UInt64, false));
        Ok(Self {
            schema: Arc::new(Schema::new(fields)),
            source_indices,
        })
    }

    fn add_provenance(
        &self,
        batch: &RecordBatch,
        first_row: u64,
        doc_prefix: &str,
    ) -> Result<(RecordBatch, u64)> {
        ensure!(
            batch.get_array_memory_size() <= MAX_DECODED_BATCH_BYTES,
            "decoded batch exceeds {MAX_DECODED_BATCH_BYTES} bytes; reduce --batch-rows"
        );
        let columns = batch.columns();
        let text = columns[self.source_indices[0]]
            .as_any()
            .downcast_ref::<StringArray>()
            .context("text is not a UTF-8 array")?;
        let ids = &columns[self.source_indices[1]];
        let mut doc_ids = StringBuilder::with_capacity(batch.num_rows(), batch.num_rows() * 80);
        let mut source_rows = UInt64Builder::with_capacity(batch.num_rows());
        let mut text_bytes = 0;
        let mut doc_id = String::with_capacity(doc_prefix.len() + 20);
        for (index, value) in text.iter().enumerate() {
            let row = first_row + index as u64;
            let value = value.with_context(|| format!("null text at source row {row}"))?;
            ensure!(!ids.is_null(index), "null id at source row {row}");
            ensure!(
                value.len() <= MAX_TEXT_BYTES,
                "text at source row {row} exceeds {MAX_TEXT_BYTES} bytes"
            );
            text_bytes += value.len() as u64;
            doc_id.clear();
            write!(doc_id, "{doc_prefix}{row}")?;
            doc_ids.append_value(&doc_id);
            source_rows.append_value(row);
        }

        // The reader already owns these buffers. Only the provenance columns
        // are newly allocated; text and metadata are shared with the writer.
        let mut columns: Vec<_> = self
            .source_indices
            .iter()
            .map(|&i| columns[i].clone())
            .collect();
        columns.push(Arc::new(doc_ids.finish()));
        columns.push(Arc::new(source_rows.finish()));
        Ok((
            RecordBatch::try_new(self.schema.clone(), columns)?,
            text_bytes,
        ))
    }
}
