use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{StringBuilder, UInt64Builder};
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::output::{Event, RunOutput};

const MAX_BATCH_ROWS: usize = 4_096;
const MAX_DECODED_BATCH_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
const ROW_GROUP_BYTES: usize = 16 * 1024 * 1024;
const PROGRESS_ROWS: u64 = 8_192;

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
#[derive(Clone, Copy, Debug, Serialize)]
pub struct IngestProgress {
    /// Rows written so far.
    pub rows_written: u64,
    /// Rows selected for this run, after applying the limit.
    pub rows_total: u64,
    /// UTF-8 text bytes written so far.
    pub text_bytes: u64,
}

/// Timings and counts for a committed ingest run.
#[derive(Debug, Serialize)]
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
}

/// Convert one immutable FineWeb Parquet shard into a local Galactus artifact.
///
/// The input must be a regular file with exactly the nine FineWeb columns. `text` and `id` must be
/// non-null UTF-8 strings; the remaining fields may be null. Source column order
/// does not matter. Output preserves input row order and adds `source_row` and
/// `doc_id` (`sha256:<input digest>:<source row>`). A prefix uses the same IDs as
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
    on_progress: impl FnMut(IngestProgress),
) -> Result<IngestStats> {
    let (_, stats) = run([input], options, || RunOutput::create(output), on_progress)?;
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
    on_progress: impl FnMut(IngestProgress),
) -> Result<(PathBuf, IngestStats)> {
    run(
        inputs.iter().map(PathBuf::as_path),
        options,
        || RunOutput::create_in(destination),
        on_progress,
    )
}

fn run<'a>(
    inputs: impl IntoIterator<Item = &'a Path>,
    options: IngestOptions,
    create_output: impl FnOnce() -> Result<RunOutput>,
    mut on_progress: impl FnMut(IngestProgress),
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
    run.event(start, Event::Started(progress))?;
    on_progress(progress);
    let properties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_max_row_group_bytes(Some(ROW_GROUP_BYTES))
        .build();
    let result = (|| {
        let mut writer = ArrowWriter::try_new(
            run.documents()?,
            first.layout.schema.clone(),
            Some(properties),
        )
        .context("open Parquet writer")?;
        let mut last_event_rows = 0;
        for source in &sources {
            let rows_before_shard = progress.rows_written;
            let rows = source.rows.min(rows_total - rows_before_shard);
            if rows == 0 {
                continue;
            }
            let doc_prefix = format!("sha256:{}:", source.sha256);
            for batch in source.reader(options.batch_rows, rows)? {
                let row = progress.rows_written - rows_before_shard;
                let context = || format!("read {} at source row {row}", source.path.display());
                let batch = batch.with_context(context)?;
                let (batch, text_bytes) = source
                    .layout
                    .add_provenance(&batch, row, &doc_prefix)
                    .with_context(context)?;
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
                    run.event(start, Event::Progress(progress))?;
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
        let file = writer.into_inner().context("finish output Parquet")?;
        file.sync_all().context("sync output Parquet")?;
        Ok(file.metadata().context("stat output Parquet")?.len())
    })();
    let output_bytes = match result {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = run.event(
                start,
                Event::Failed {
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
        rows_per_second: if ingest_seconds > 0.0 {
            progress.rows_written as f64 / ingest_seconds
        } else {
            0.0
        },
    };
    run.event(start, Event::Finished(progress))?;
    let path = run.path().to_owned();
    run.commit(&sources, options, &stats)?;
    Ok((path, stats))
}

#[derive(Serialize)]
pub(crate) struct Source<'a> {
    pub(crate) path: &'a Path,
    sha256: String,
    rows: u64,
    bytes: u64,
    #[serde(skip)]
    layout: Layout,
}

impl<'a> Source<'a> {
    fn open(path: &'a Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let metadata = file
            .metadata()
            .with_context(|| format!("stat {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "{} is not a regular file",
            path.display()
        );
        let sha256 = sha256(&mut file).with_context(|| format!("hash {}", path.display()))?;
        file.rewind()
            .with_context(|| format!("rewind {}", path.display()))?;
        let builder = ParquetRecordBatchReaderBuilder::try_new(file)
            .with_context(|| format!("read Parquet metadata from {}", path.display()))?;
        let rows = u64::try_from(builder.metadata().file_metadata().num_rows())
            .with_context(|| format!("negative Parquet row count in {}", path.display()))?;
        let layout = Layout::new(builder.schema())
            .with_context(|| format!("invalid FineWeb schema in {}", path.display()))?;
        Ok(Self {
            path,
            sha256,
            rows,
            bytes: metadata.len(),
            layout,
        })
    }

    fn reader(&self, batch_rows: NonZeroUsize, rows: u64) -> Result<ParquetRecordBatchReader> {
        let file =
            File::open(self.path).with_context(|| format!("open {}", self.path.display()))?;
        let context = || format!("build Parquet reader for {}", self.path.display());
        let mut builder = ParquetRecordBatchReaderBuilder::try_new(file)
            .with_context(context)?
            .with_batch_size(batch_rows.get());
        if rows < self.rows {
            builder = builder.with_limit(usize::try_from(rows).context("row limit exceeds usize")?);
        }
        builder.build().with_context(context)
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
