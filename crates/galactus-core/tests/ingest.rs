//! Exercise local ingest through its public entry point with real Parquet.
mod common;

use std::fs::{self, File};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray, UInt64Array};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde_json::{Value, json};

use galactus_core::{IngestOptions, ingest};

fn fineweb(text: Vec<Option<&str>>) -> Result<RecordBatch> {
    let rows = text.len();
    // Source field order is intentionally different from output order.
    let columns: [(&str, ArrayRef); 9] = [
        (
            "id",
            Arc::new(StringArray::from_iter_values(
                (0..rows).map(|row| format!("web:{row}")),
            )),
        ),
        ("text", Arc::new(StringArray::from(text))),
        (
            "dump",
            Arc::new(StringArray::from(vec!["CC-MAIN-2024-51"; rows])),
        ),
        ("url", Arc::new(StringArray::from(vec![None::<&str>; rows]))),
        (
            "date",
            Arc::new(StringArray::from(vec!["2024-12-01"; rows])),
        ),
        (
            "file_path",
            Arc::new(StringArray::from(vec!["crawl/a.warc.gz"; rows])),
        ),
        ("language", Arc::new(StringArray::from(vec!["en"; rows]))),
        (
            "language_score",
            Arc::new(Float64Array::from(vec![Some(0.9); rows])),
        ),
        ("token_count", Arc::new(Int64Array::from(vec![4; rows]))),
    ];
    Ok(RecordBatch::try_from_iter(columns)?)
}

fn write_source(path: &Path, batch: &RecordBatch) -> Result<()> {
    common::disable_cache();
    let mut writer = ArrowWriter::try_new(File::create(path)?, batch.schema(), None)?;
    writer.write(batch)?;
    writer.close()?;
    Ok(())
}

fn read_document_batches(dir: &Path) -> Result<Vec<RecordBatch>> {
    Ok(
        ParquetRecordBatchReaderBuilder::try_new(File::open(dir.join("documents.parquet"))?)?
            .build()?
            .collect::<Result<_, _>>()?,
    )
}

fn options(batch_rows: usize, limit: Option<usize>) -> IngestOptions {
    IngestOptions {
        batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
        limit,
    }
}

#[test]
fn preserves_values_and_row_identity_across_batches_and_paths() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.parquet");
    let moved_source = temp.path().join("moved.parquet");
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    let sample = temp.path().join("sample");
    let input = fineweb(vec![Some("snowman ☃"), Some("δ"), Some("δ"), Some("")])?;
    write_source(&source, &input)?;
    fs::copy(&source, &moved_source)?;

    let mut observed = Vec::new();
    let stats = ingest(&source, &first, options(1, None), |p| {
        observed.push(p.rows_written)
    })?;
    ingest(&moved_source, &second, options(3, None), |_| {})?;
    ingest(&source, &sample, options(3, Some(2)), |_| {})?;
    assert_eq!(observed, [0, 1, 2, 3, 4]);
    assert_eq!(
        (stats.input_rows, stats.rows_written, stats.text_bytes),
        (4, 4, 15)
    );

    let all = read_document_batches(&first)?;
    assert_eq!(all, read_document_batches(&second)?);
    assert_eq!(all[0].slice(0, 2), read_document_batches(&sample)?[0]);
    let output = &all[0];
    for (i, field) in input.schema().fields().iter().enumerate() {
        assert_eq!(Some(input.column(i)), output.column_by_name(field.name()));
    }
    let source_rows = UInt64Array::from(vec![0, 1, 2, 3]);
    assert_eq!(
        output.column_by_name("source_row").unwrap().as_ref(),
        &source_rows
    );
    let doc_ids = StringArray::from_iter_values(
        (0..4).map(|row| format!("sha256:{}:{row}", stats.input_sha256)),
    );
    assert_eq!(output.column_by_name("doc_id").unwrap().as_ref(), &doc_ids);
    let manifest: Value = serde_json::from_slice(&fs::read(first.join("manifest.json"))?)?;
    assert_eq!(manifest["rows"], json!(4));
    assert_eq!(manifest["input_sha256"], json!(stats.input_sha256));
    let events = fs::read_to_string(first.join("events.jsonl"))?;
    let events = events
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(events[0]["type"], "stage_started");
    assert_eq!(events[1]["type"], "stage_finished");
    assert_eq!(events[1]["rows_written"], 4);
    assert!(ingest(&source, &first, options(1, None), |_| {}).is_err());
    assert_eq!(all, read_document_batches(&first)?);
    Ok(())
}

#[test]
fn commits_empty_shards_and_zero_row_prefixes() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("empty.parquet");
    let nonempty = temp.path().join("nonempty.parquet");
    write_source(&source, &fineweb(vec![])?)?;
    write_source(&nonempty, &fineweb(vec![Some("present")])?)?;

    for (name, source, limit) in [("empty", source, None), ("zero", nonempty, Some(0))] {
        let output = temp.path().join(name);
        let stats = ingest(&source, &output, options(1, limit), |_| {})?;
        assert_eq!(stats.rows_written, 0);
        assert!(read_document_batches(&output)?.is_empty());
        assert!(output.join("manifest.json").is_file());
    }
    Ok(())
}

#[test]
fn rejects_bad_input_without_publishing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let null_text = temp.path().join("null-text.parquet");
    let missing_fields = temp.path().join("missing.parquet");
    let truncated = temp.path().join("truncated.parquet");
    write_source(&null_text, &fineweb(vec![Some("first batch"), None])?)?;
    let columns: [(&str, ArrayRef); 1] = [("text", Arc::new(StringArray::from(vec!["x"])))];
    write_source(&missing_fields, &RecordBatch::try_from_iter(columns)?)?;
    fs::write(&truncated, b"PAR1")?;
    for (name, input, message) in [
        ("null", null_text, "null text at source row 1"),
        ("missing", missing_fields, "missing column"),
        ("truncated", truncated, "read Parquet metadata"),
    ] {
        let output = temp.path().join(name);
        let err = ingest(&input, &output, options(1, None), |_| {}).unwrap_err();
        assert!(format!("{err:#}").contains(message), "{err:#}");
        assert!(!output.join("manifest.json").exists());
    }
    Ok(())
}
