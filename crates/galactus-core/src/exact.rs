use std::fs::File;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder};
use arrow_array::{Array, RecordBatch};
use arrow_schema::{DataType, Field, Schema};
use galactus_kernels::{ExactIndex, Observation};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ArrowReaderMetadata, ParquetRecordBatchReaderBuilder};
use serde::{Deserialize, Serialize};

use crate::document_run::{DocumentRun, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::ingest::MAX_BATCH_ROWS;
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "dedup";

/// Read batch size and index capacity for exact deduplication.
#[derive(Clone, Copy, Debug)]
pub struct ExactOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// Stop without publishing if more distinct texts require indexing.
    pub max_entries: NonZeroUsize,
}

impl Default for ExactOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
            max_entries: NonZeroUsize::new(1_000_000).unwrap(),
        }
    }
}

/// Counts after each processed batch.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct ExactProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows retained so far.
    pub rows_kept: u64,
    /// Rows dropped so far.
    pub rows_dropped: u64,
}

impl Rows for ExactProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// Counts, output sizes and elapsed time for a completed exact dedup run.
#[derive(Debug, Deserialize, Serialize)]
pub struct ExactStats {
    /// Final row counts.
    #[serde(flatten)]
    pub rows: ExactProgress,
    /// Bytes in the retained document Parquet file.
    pub documents_bytes: u64,
    /// Bytes in the decision Parquet file.
    pub decisions_bytes: u64,
    /// Time from opening the committed input through syncing the Parquet files.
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
    max_entries: usize,
}

/// Keep the first byte-identical text from a committed Galactus run.
///
/// Input order, text and document IDs are preserved. `decisions.parquet` contains
/// one row per input document, in input order. Dropped rows carry the reason
/// `exact_duplicate` and the retained document's ID. Output is placed in a fresh
/// run directory under `destination`.
///
/// # Errors
///
/// Returns an error for invalid or incomplete artifacts, index exhaustion, or
/// unsuccessful I/O. The input must remain immutable. No completion manifest is
/// published on failure.
pub fn exact_dedup(
    input: &Path,
    destination: &Path,
    options: ExactOptions,
    mut on_progress: impl FnMut(ExactProgress),
) -> Result<(PathBuf, ExactStats)> {
    ensure!(
        options.batch_rows.get() <= MAX_BATCH_ROWS,
        "batch rows must be at most {MAX_BATCH_ROWS}"
    );
    let start = Instant::now();
    let input = DocumentRun::open(input)?;
    // Served from the result cache when this input and options ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "exact",
                "1",
                &crate::cache::documents_fingerprint(&input.path)?,
                &options.max_entries.get().to_string(),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<ExactStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "exact",
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }
    let mut representatives = Representatives::new(input.documents()?)
        .with_context(|| format!("open document reader for {}", input.path.display()))?;
    input.check_rows(representatives.row_ends.last().copied().unwrap_or(0))?;
    // Parquet's File adapter seeks. A cloned File would share its offset with
    // the representative reader while the sequential reader is still in use.
    let sequential = input.documents()?;
    let mut reader = ParquetRecordBatchReaderBuilder::new_with_metadata(
        sequential,
        representatives.metadata.clone(),
    )
    .with_batch_size(options.batch_rows.get())
    .build()
    .context("build exact dedup reader")?;
    let schema = representatives.metadata.schema().clone();
    let decision_schema = Arc::new(Schema::new(vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("kept", DataType::Boolean, false),
        Field::new("reason", DataType::Utf8, true),
        Field::new("representative_doc_id", DataType::Utf8, true),
    ]));
    let mut rows = ExactProgress {
        rows_total: input.rows,
        rows_read: 0,
        rows_kept: 0,
        rows_dropped: 0,
    };
    let mut index = ExactIndex::new(options.max_entries.get());
    let stage = FilterStage {
        name: STAGE,
        destination,
        start,
        documents: schema,
        decisions: decision_schema.clone(),
    };
    let written = stage.run(
        &mut reader,
        &mut rows,
        |batch, rows| {
            let first_row = rows.rows_read;
            let text = strings(&batch, "text")?;
            let doc_ids = strings(&batch, "doc_id")?;
            let mut kept = BooleanBuilder::with_capacity(batch.num_rows());
            let mut reasons = StringBuilder::new();
            let mut kept_ids = StringBuilder::new();
            for row in 0..batch.num_rows() {
                let position = first_row + row as u64;
                let text = document_text(text, doc_ids, row, position)?;
                let found = index.observe(text.as_bytes(), position, |previous| {
                    representatives.find(previous, first_row, &batch, text)
                })?;
                match found {
                    Observation::First => {
                        kept.append_value(true);
                        reasons.append_null();
                        kept_ids.append_null();
                    }
                    Observation::Duplicate(doc_id) => {
                        kept.append_value(false);
                        reasons.append_value("exact_duplicate");
                        kept_ids.append_value(doc_id);
                    }
                    Observation::Full => bail!(
                        "exact dedup index reached --max-entries={} at document row {position}",
                        options.max_entries
                    ),
                }
            }
            let keep = kept.finish();
            let decisions = RecordBatch::try_new(
                decision_schema.clone(),
                vec![
                    batch
                        .column_by_name("doc_id")
                        .context("missing doc_id column")?
                        .clone(),
                    Arc::new(keep.clone()),
                    Arc::new(reasons.finish()),
                    Arc::new(kept_ids.finish()),
                ],
            )?;
            rows.rows_read += batch.num_rows() as u64;
            rows.rows_kept += keep.true_count() as u64;
            rows.rows_dropped = rows.rows_read - rows.rows_kept;
            Ok(Classified {
                documents: batch,
                keep,
                decisions,
            })
        },
        &mut on_progress,
    )?;
    let stats = ExactStats {
        rows,
        documents_bytes: written.documents_bytes,
        decisions_bytes: written.decisions_bytes,
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    let output = written.output;
    let path = output.path().to_owned();
    output.publish(
        &stats,
        &Manifest {
            schema_version: 1,
            operation: "exact",
            input: &input.path,
            documents: DOCUMENTS,
            decisions: DECISIONS,
            rows: rows.rows_kept,
            max_entries: options.max_entries.get(),
        },
    )?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "exact", &path);
        crate::cache::record(
            root,
            "exact",
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}

struct Representatives {
    file: File,
    metadata: ArrowReaderMetadata,
    projection: ProjectionMask,
    row_ends: Vec<u64>,
    last: Option<(u64, String, String)>,
}

impl Representatives {
    fn new(file: File) -> Result<Self> {
        let metadata = ArrowReaderMetadata::load(&file, Default::default())?;
        let schema = metadata.schema();
        let text = schema.index_of("text").context("missing text column")?;
        let doc_id = schema.index_of("doc_id").context("missing doc_id column")?;
        for index in [text, doc_id] {
            let field = schema.field(index);
            ensure!(
                field.data_type() == &DataType::Utf8,
                "expected UTF-8 column {:?}",
                field.name()
            );
        }
        let projection = ProjectionMask::roots(metadata.parquet_schema(), [text, doc_id]);
        let mut end = 0_u64;
        let mut row_ends = Vec::with_capacity(metadata.metadata().num_row_groups());
        for group in metadata.metadata().row_groups() {
            let rows = u64::try_from(group.num_rows()).context("negative row group size")?;
            end = end
                .checked_add(rows)
                .context("Parquet row count exceeds u64")?;
            row_ends.push(end);
        }
        Ok(Self {
            file,
            metadata,
            projection,
            row_ends,
            last: None,
        })
    }

    fn reader(&self) -> Result<ParquetRecordBatchReaderBuilder<File>> {
        let file = self
            .file
            .try_clone()
            .context("clone document file descriptor")?;
        Ok(ParquetRecordBatchReaderBuilder::new_with_metadata(
            file,
            self.metadata.clone(),
        ))
    }

    fn find(
        &mut self,
        position: u64,
        first_row: u64,
        batch: &RecordBatch,
        text: &str,
    ) -> Result<Option<String>> {
        if position >= first_row {
            let row = usize::try_from(position - first_row).context("invalid batch row offset")?;
            let candidate = strings(batch, "text")?;
            ensure!(
                row < candidate.len() && !candidate.is_null(row),
                "invalid representative row {position}"
            );
            return (candidate.value(row) == text)
                .then(|| strings(batch, "doc_id").map(|ids| ids.value(row).to_owned()))
                .transpose();
        }

        // A hit outside this batch reads only the text and ID of the candidate.
        // The one-row cache handles repeated copies of the same representative.
        if let Some((cached, candidate, id)) = &self.last
            && *cached == position
        {
            return Ok((candidate == text).then(|| id.clone()));
        }
        let group = self.row_ends.partition_point(|end| *end <= position);
        ensure!(
            group < self.row_ends.len(),
            "representative row {position} is outside the input"
        );
        let start = if group == 0 {
            0
        } else {
            self.row_ends[group - 1]
        };
        let offset = usize::try_from(position - start).context("row group offset exceeds usize")?;
        let mut reader = self
            .reader()?
            .with_row_groups(vec![group])
            .with_projection(self.projection.clone())
            .with_offset(offset)
            .with_limit(1)
            .build()
            .with_context(|| format!("build reader for representative row {position}"))?;
        let candidate = reader
            .next()
            .transpose()
            .with_context(|| format!("read representative row {position}"))?
            .with_context(|| format!("missing representative row {position}"))?;
        let candidate_text = strings(&candidate, "text")?;
        let candidate_id = strings(&candidate, "doc_id")?;
        ensure!(
            candidate.num_rows() == 1 && !candidate_text.is_null(0) && !candidate_id.is_null(0),
            "invalid representative row {position}"
        );
        let value = candidate_text.value(0);
        let id = candidate_id.value(0);
        self.last = Some((position, value.to_owned(), id.to_owned()));
        Ok((value == text).then(|| id.to_owned()))
    }
}
