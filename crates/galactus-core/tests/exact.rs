//! Exercise exact dedup with representatives in earlier Parquet row groups.
mod common;

use std::fs::{self, File};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, BooleanArray, RecordBatch, StringArray};
use galactus_core::{ExactOptions, exact_dedup};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::file::properties::WriterProperties;
use serde_json::json;

fn write_input(input: &Path) -> Result<()> {
    common::disable_cache();
    fs::create_dir(input)?;
    let text = ["ø", "unique", "", "same", "same", "ø", "Same", ""];
    let columns: [(&str, ArrayRef); 2] = [
        ("text", Arc::new(StringArray::from(text.to_vec()))),
        (
            "doc_id",
            Arc::new(StringArray::from(vec![
                "a", "b", "c", "d", "e", "f", "g", "h",
            ])),
        ),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let properties = WriterProperties::builder()
        .set_max_row_group_row_count(Some(2))
        .build();
    let mut writer = ArrowWriter::try_new(
        File::create(input.join("documents.parquet"))?,
        batch.schema(),
        Some(properties),
    )?;
    writer.write(&batch)?;
    writer.close()?;
    fs::write(
        input.join("manifest.json"),
        serde_json::to_vec(&json!({
            "schema_version": 1,
            "documents": "documents.parquet",
            "rows": 8,
        }))?,
    )?;
    Ok(())
}

fn read_parquet(path: &Path) -> Result<RecordBatch> {
    let mut reader = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?.build()?;
    let batch = reader.next().transpose()?.expect("one small output batch");
    assert!(reader.next().is_none());
    Ok(batch)
}

#[test]
fn keeps_first_text_and_records_representatives_across_row_groups() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_input(&input)?;

    for batch_rows in [1, 8] {
        let (run, stats) = exact_dedup(
            &input,
            temp.path(),
            ExactOptions {
                batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
                ..ExactOptions::default()
            },
            |_| {},
        )?;
        assert_eq!(
            (
                stats.rows.rows_read,
                stats.rows.rows_kept,
                stats.rows.rows_dropped
            ),
            (8, 5, 3)
        );
        let documents = read_parquet(&run.join("documents.parquet"))?;
        let decisions = read_parquet(&run.join("decisions.parquet"))?;
        let ids = StringArray::from(vec!["a", "b", "c", "d", "g"]);
        let kept = BooleanArray::from(vec![true, true, true, true, false, false, true, false]);
        let reasons = StringArray::from(vec![
            None,
            None,
            None,
            None,
            Some("exact_duplicate"),
            Some("exact_duplicate"),
            None,
            Some("exact_duplicate"),
        ]);
        let representatives = StringArray::from(vec![
            None,
            None,
            None,
            None,
            Some("d"),
            Some("a"),
            None,
            Some("c"),
        ]);
        assert_eq!(documents.column_by_name("doc_id").unwrap().as_ref(), &ids);
        assert_eq!(decisions.column_by_name("kept").unwrap().as_ref(), &kept);
        assert_eq!(
            decisions.column_by_name("reason").unwrap().as_ref(),
            &reasons
        );
        assert_eq!(
            decisions
                .column_by_name("representative_doc_id")
                .unwrap()
                .as_ref(),
            &representatives
        );
        assert!(run.join("manifest.json").is_file());
    }
    Ok(())
}
