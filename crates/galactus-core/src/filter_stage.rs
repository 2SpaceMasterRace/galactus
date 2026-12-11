//! The read → classify → write loop shared by stages that keep, edit or drop
//! documents and record one decision row per input document.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::{Array, BooleanArray, RecordBatch, StringArray};
use arrow_schema::{ArrowError, SchemaRef};
use arrow_select::filter::filter_record_batch;
use serde::Serialize;

use crate::ingest::{MAX_DECODED_BATCH_BYTES, MAX_TEXT_BYTES, PROGRESS_ROWS};
use crate::output::{DECISIONS, DOCUMENTS, Event, RunOutput, finish_parquet};

/// Running counts a stage reports in events and progress callbacks.
pub(crate) trait Rows: Copy + Serialize {
    fn read(&self) -> u64;
    fn total(&self) -> u64;
}

/// One classified input batch.
pub(crate) struct Classified {
    /// Every input row, with any edits applied.
    pub(crate) documents: RecordBatch,
    /// Which rows of `documents` to write.
    pub(crate) keep: BooleanArray,
    /// One row per input row, in input order.
    pub(crate) decisions: RecordBatch,
}

/// The written, unpublished run and the sizes of its Parquet files.
pub(crate) struct Written {
    pub(crate) output: RunOutput,
    pub(crate) documents_bytes: u64,
    pub(crate) decisions_bytes: u64,
}

pub(crate) struct FilterStage<'a> {
    pub(crate) name: &'static str,
    pub(crate) destination: &'a Path,
    pub(crate) start: Instant,
    pub(crate) documents: SchemaRef,
    pub(crate) decisions: SchemaRef,
}

impl FilterStage<'_> {
    /// Classify each batch and write retained documents and decisions to a
    /// fresh run. `classify` must advance `rows.read()` by the batch size.
    ///
    /// On error a failure event is recorded and nothing is published. On
    /// success the caller publishes with [`RunOutput::publish`].
    pub(crate) fn run<R: Rows>(
        self,
        reader: impl IntoIterator<Item = Result<RecordBatch, ArrowError>>,
        rows: &mut R,
        mut classify: impl FnMut(RecordBatch, &mut R) -> Result<Classified>,
        mut on_progress: impl FnMut(R),
    ) -> Result<Written> {
        let mut output = RunOutput::create_in(self.destination)?;
        output.event(self.name, self.start, Event::Started(*rows))?;
        on_progress(*rows);
        let write = |output: &mut RunOutput| -> Result<(u64, u64)> {
            let mut documents = output.writer(DOCUMENTS, self.documents.clone())?;
            let mut decisions = output.writer(DECISIONS, self.decisions.clone())?;
            let mut last_event_rows = 0;
            for batch in reader {
                let first_row = rows.read();
                let batch = batch.with_context(|| format!("read document row {first_row}"))?;
                ensure!(
                    batch.get_array_memory_size() <= MAX_DECODED_BATCH_BYTES,
                    "decoded batch exceeds {MAX_DECODED_BATCH_BYTES} bytes; reduce --batch-rows"
                );
                let size = batch.num_rows() as u64;
                let classified = classify(batch, rows)?;
                debug_assert_eq!(rows.read(), first_row + size);
                let kept = classified.keep.true_count();
                if kept == classified.documents.num_rows() {
                    documents.write(&classified.documents)
                } else if kept > 0 {
                    documents.write(
                        &filter_record_batch(&classified.documents, &classified.keep)
                            .context("select retained documents")?,
                    )
                } else {
                    Ok(())
                }
                .context("write retained documents")?;
                decisions
                    .write(&classified.decisions)
                    .context("write decisions")?;
                on_progress(*rows);
                if rows.read() - last_event_rows >= PROGRESS_ROWS {
                    output.event(self.name, self.start, Event::Progress(*rows))?;
                    last_event_rows = rows.read();
                }
            }
            ensure!(
                rows.read() == rows.total(),
                "expected {} document rows, read {}",
                rows.total(),
                rows.read()
            );
            Ok((
                finish_parquet(documents, DOCUMENTS)?,
                finish_parquet(decisions, DECISIONS)?,
            ))
        };
        match write(&mut output) {
            Ok((documents_bytes, decisions_bytes)) => {
                output.event(self.name, self.start, Event::Finished(*rows))?;
                Ok(Written {
                    output,
                    documents_bytes,
                    decisions_bytes,
                })
            }
            Err(error) => {
                let _ = output.event(
                    self.name,
                    self.start,
                    Event::<R>::Failed {
                        message: format!("{error:#}"),
                    },
                );
                Err(error)
            }
        }
    }
}

/// The text of one input row, after the checks every stage applies.
pub(crate) fn document_text<'a>(
    text: &'a StringArray,
    ids: &StringArray,
    row: usize,
    position: u64,
) -> Result<&'a str> {
    ensure!(!text.is_null(row), "null text at document row {position}");
    ensure!(!ids.is_null(row), "null doc_id at document row {position}");
    let value = text.value(row);
    ensure!(
        value.len() <= MAX_TEXT_BYTES,
        "text at document row {position} exceeds {MAX_TEXT_BYTES} bytes"
    );
    Ok(value)
}
