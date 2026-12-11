//! Remove lines repeated across many documents (Llama 3).

use std::collections::HashMap;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use arrow_array::builder::{BooleanBuilder, StringBuilder, UInt64Builder};
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use galactus_kernels::{Cut, cut_lines, lines};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "dedup";

/// Repeat threshold, bucket size and batch size for line dedup.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct LinesOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// A line seen more than this many times in its bucket is removed everywhere in it.
    pub max_repeats: u32,
    /// Documents per counting bucket. Llama 3 used 30 million.
    pub bucket_docs: NonZeroU64,
}

impl Default for LinesOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
            max_repeats: 6,
            bucket_docs: NonZeroU64::new(30_000_000).unwrap(),
        }
    }
}

/// Counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct LinesProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows written, including edited rows.
    pub rows_kept: u64,
    /// Rows whose every line was removed.
    pub rows_dropped: u64,
    /// Kept rows with some lines removed.
    pub rows_edited: u64,
    /// Nonblank lines read.
    pub lines_read: u64,
    /// Nonblank lines removed.
    pub lines_removed: u64,
}

impl Rows for LinesProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// Counts, output sizes and time for a completed line dedup run.
#[derive(Debug, Deserialize, Serialize)]
pub struct LinesStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: LinesProgress,
    /// Buckets counted.
    pub buckets: u64,
    /// Most distinct lines held for one bucket.
    pub max_distinct_lines: u64,
    /// Bytes in the output documents file.
    pub documents_bytes: u64,
    /// Bytes in the output decisions file.
    pub decisions_bytes: u64,
    /// Time through syncing both Parquet files.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    documents: &'static str,
    decisions: &'static str,
    rows: u64,
    options: LinesOptions,
}

/// Line counts for the bucket being written.
struct Bucket {
    index: u64,
    counts: HashMap<u64, u32>,
}

/// Remove every copy of a line that appears more than `max_repeats` times
/// among the documents of its bucket.
///
/// Buckets are consecutive runs of `bucket_docs` rows. Each is read twice:
/// once to count exact nonblank lines, once to cut them. A document whose
/// every line is removed is dropped; one with some removed is edited and
/// kept. Lines are compared by 64-bit hash: at 100 million distinct lines
/// the chance of any collision is about 0.03%.
///
/// Memory grows with distinct lines per bucket, about 30 bytes each.
///
/// # Errors
///
/// Fails on invalid input or I/O. Failed runs do not publish a manifest.
pub fn line_dedup(
    input: &Path,
    destination: &Path,
    options: LinesOptions,
    mut on_progress: impl FnMut(LinesProgress),
) -> Result<(PathBuf, LinesStats)> {
    let start = Instant::now();
    let input = DocumentRun::open(input)?;
    // Served from the result cache when this input and options ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "lines",
                "1",
                &crate::cache::documents_fingerprint(&input.path)?,
                &crate::cache::canonical_options(&options, &["batch_rows"]),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<LinesStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "lines",
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }
    let (reader, schema) = input.reader(options.batch_rows, &["text", "doc_id"])?;
    let decision_schema = Arc::new(Schema::new(decision_fields([Field::new(
        "lines_removed",
        DataType::UInt64,
        false,
    )])));
    let mut rows = LinesProgress {
        rows_total: input.rows,
        ..LinesProgress::default()
    };
    let mut bucket: Option<Bucket> = None;
    let mut buckets = 0;
    let mut max_distinct_lines = 0;
    let mut spans = Vec::new();
    let stage = FilterStage {
        name: STAGE,
        destination,
        start,
        documents: schema,
        decisions: decision_schema.clone(),
    };
    let written = stage.run(
        reader,
        &mut rows,
        |batch, rows| {
            let first_row = rows.rows_read;
            let ids = strings(&batch, "doc_id")?;
            let text = strings(&batch, "text")?;
            let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
            let mut reasons = StringBuilder::new();
            let mut removed = UInt64Builder::with_capacity(batch.num_rows());
            let mut edits = Vec::new();
            for row in 0..batch.num_rows() {
                let position = first_row + row as u64;
                let index = position / options.bucket_docs;
                if bucket.as_ref().is_none_or(|b| b.index != index) {
                    let counts = count_bucket(&input, index, options)?;
                    buckets += 1;
                    max_distinct_lines = max_distinct_lines.max(counts.len() as u64);
                    bucket = Some(Bucket { index, counts });
                }
                let counts = &bucket.as_ref().expect("bucket was just set").counts;
                let value = document_text(text, ids, row, position)?;
                let cut = cut_lines(value, &mut spans, |line| {
                    rows.lines_read += 1;
                    let count = counts.get(&xxh3_64(line.as_bytes())).copied();
                    let count = count.with_context(|| {
                        format!("line at row {position} missing from its bucket count")
                    })?;
                    Ok::<_, anyhow::Error>(count > options.max_repeats)
                })?;
                let (kept, reason, lines) = match cut {
                    Cut::Unchanged => (true, None, 0),
                    Cut::All { removed } => (false, Some("duplicate_lines_only"), removed),
                    Cut::Some { text, removed } => {
                        edits.push((row, text));
                        (true, Some("duplicate_lines_removed"), removed)
                    }
                };
                rows.lines_removed += lines;
                keep.append_value(kept);
                reasons.append_option(reason);
                removed.append_value(lines);
            }
            let keep = keep.finish();
            rows.rows_read += batch.num_rows() as u64;
            rows.rows_kept += keep.true_count() as u64;
            rows.rows_dropped = rows.rows_read - rows.rows_kept;
            rows.rows_edited += edits.len() as u64;
            let decisions = RecordBatch::try_new(
                decision_schema.clone(),
                vec![
                    batch
                        .column_by_name("doc_id")
                        .context("missing doc_id column")?
                        .clone(),
                    Arc::new(keep.clone()),
                    Arc::new(reasons.finish()),
                    Arc::new(StringArray::new_null(batch.num_rows())),
                    Arc::new(removed.finish()),
                ],
            )?;
            Ok(Classified {
                documents: replace_text(batch, edits)?,
                keep,
                decisions,
            })
        },
        &mut on_progress,
    )?;
    let stats = LinesStats {
        rows,
        buckets,
        max_distinct_lines,
        documents_bytes: written.documents_bytes,
        decisions_bytes: written.decisions_bytes,
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    let path = written.output.path().to_owned();
    written.output.publish(
        &stats,
        &Manifest {
            schema_version: 1,
            operation: "lines",
            input: &input.path,
            documents: DOCUMENTS,
            decisions: DECISIONS,
            rows: rows.rows_kept,
            options,
        },
    )?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "lines", &path);
        crate::cache::record(
            root,
            "lines",
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}

/// Count each nonblank line's occurrences in bucket `index`.
fn count_bucket(
    input: &DocumentRun,
    index: u64,
    options: LinesOptions,
) -> Result<HashMap<u64, u32>> {
    let size = options.bucket_docs.get();
    let offset = index * size;
    let mut counts: HashMap<u64, u32> = HashMap::new();
    let mut row = offset;
    for batch in input.columns(
        &["text"],
        options.batch_rows,
        offset,
        size.min(input.rows - offset),
    )? {
        let batch = batch.with_context(|| format!("count lines at row {row}"))?;
        let text = strings(&batch, "text")?;
        for value in text.iter().flatten() {
            for range in lines(value) {
                let count = counts.entry(xxh3_64(value[range].as_bytes())).or_default();
                *count = count.saturating_add(1);
            }
        }
        row += batch.num_rows() as u64;
    }
    Ok(counts)
}

/// `batch` with the `text` of each edited row replaced.
fn replace_text(batch: RecordBatch, edits: Vec<(usize, String)>) -> Result<RecordBatch> {
    if edits.is_empty() {
        return Ok(batch);
    }
    let text = strings(&batch, "text")?;
    let mut edits = edits.into_iter().peekable();
    let replaced = StringArray::from_iter((0..text.len()).map(|row| {
        Some(match edits.next_if(|(edited, _)| *edited == row) {
            Some((_, value)) => std::borrow::Cow::Owned(value),
            None => std::borrow::Cow::Borrowed(text.value(row)),
        })
    }));
    let mut columns = batch.columns().to_vec();
    columns[batch.schema().index_of("text")?] = Arc::new(replaced);
    Ok(RecordBatch::try_new(batch.schema(), columns)?)
}
