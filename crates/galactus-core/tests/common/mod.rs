//! Write small run directories and read stage output back.

// Each test crate uses a different subset of these helpers.
#![allow(dead_code)]

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{Array, ArrayRef, RecordBatch, StringArray};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::file::properties::WriterProperties;
use serde_json::json;

/// One input row. Document IDs are `d0`, `d1`, … in row order.
#[derive(Clone, Copy, Default)]
pub(crate) struct Row<'a> {
    pub(crate) text: &'a str,
    pub(crate) url: Option<&'a str>,
    pub(crate) date: Option<&'a str>,
}

pub(crate) fn text(text: &str) -> Row<'_> {
    Row {
        text,
        ..Row::default()
    }
}

/// Keep stage tests deterministic: the result cache is exercised only where
/// a test opts in by clearing this variable itself.
pub(crate) fn disable_cache() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once before any stage spawns worker threads.
        unsafe { std::env::set_var("GALACTUS_NO_CACHE", "1") };
    });
}

/// Write `rows` as a completed run with two-row row groups, so repeats land
/// in different row groups and batches.
pub(crate) fn write_run(dir: &Path, rows: &[Row]) -> Result<()> {
    disable_cache();
    fs::create_dir(dir)?;
    let columns: [(&str, ArrayRef); 4] = [
        (
            "text",
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.text))),
        ),
        (
            "doc_id",
            Arc::new(StringArray::from_iter_values(
                (0..rows.len()).map(|row| format!("d{row}")),
            )),
        ),
        (
            "url",
            Arc::new(StringArray::from(
                rows.iter().map(|r| r.url).collect::<Vec<_>>(),
            )),
        ),
        (
            "date",
            Arc::new(StringArray::from(
                rows.iter().map(|r| r.date).collect::<Vec<_>>(),
            )),
        ),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let properties = WriterProperties::builder()
        .set_max_row_group_row_count(Some(2))
        .build();
    let mut writer = ArrowWriter::try_new(
        File::create(dir.join("documents.parquet"))?,
        batch.schema(),
        Some(properties),
    )?;
    writer.write(&batch)?;
    writer.close()?;
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(
            &json!({ "schema_version": 1, "documents": "documents.parquet", "rows": rows.len() }),
        )?,
    )?;
    Ok(())
}

pub(crate) fn read(path: &Path) -> Result<RecordBatch> {
    let builder = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?;
    let schema = builder.schema().clone();
    let batches = builder.build()?.collect::<Result<Vec<_>, _>>()?;
    Ok(arrow_select::concat::concat_batches(&schema, &batches)?)
}

/// A string column as owned optional values.
pub(crate) fn strings(batch: &RecordBatch, name: &str) -> Vec<Option<String>> {
    let array = batch.column_by_name(name).unwrap();
    let array = array.as_any().downcast_ref::<StringArray>().unwrap();
    array.iter().map(|v| v.map(str::to_owned)).collect()
}

/// A column as a concrete array type.
pub(crate) fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> &'a T {
    batch
        .column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<T>()
        .unwrap()
}

/// Kept flags from a decisions file.
pub(crate) fn kept(decisions: &RecordBatch) -> Vec<bool> {
    let array = column::<arrow_array::BooleanArray>(decisions, "kept");
    (0..array.len()).map(|row| array.value(row)).collect()
}
