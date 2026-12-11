//! Run Bloom dedup over a real run directory, one case per scope.

use std::fs::{self, File};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{Array, ArrayRef, BooleanArray, RecordBatch, StringArray, UInt64Array};
use galactus_core::{BloomOptions, BloomScope, bloom_dedup};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};

/// One input row: text and URL.
type Row<'a> = (&'a str, Option<&'a str>);

/// Expected decision: kept, reason, paragraphs removed, and output text if kept.
type Expected<'a> = (bool, Option<&'a str>, u64, Option<&'a str>);

fn check(scope: BloomScope, rows: &[Row], expected: &[Expected]) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, rows)?;
    let options = BloomOptions {
        // Two-row batches and row groups put repeats across batch boundaries.
        batch_rows: NonZeroUsize::new(2).unwrap(),
        scope,
        filter_bytes: NonZeroUsize::new(1 << 20).unwrap(),
        audit: true,
    };
    let (run, stats) = bloom_dedup(&input, &temp.path().join("out"), options, |_| {})?;

    let decisions = read(&run.join("decisions.parquet"))?;
    let ids: Vec<String> = (0..rows.len()).map(|row| format!("d{row}")).collect();
    assert_eq!(
        column::<StringArray>(&decisions, "doc_id"),
        &StringArray::from(ids.clone())
    );
    let kept = BooleanArray::from(expected.iter().map(|e| e.0).collect::<Vec<_>>());
    let reasons = StringArray::from(expected.iter().map(|e| e.1).collect::<Vec<_>>());
    let removed = UInt64Array::from(expected.iter().map(|e| e.2).collect::<Vec<_>>());
    assert_eq!(column::<BooleanArray>(&decisions, "kept"), &kept, "{scope}");
    assert_eq!(
        column::<StringArray>(&decisions, "reason"),
        &reasons,
        "{scope}"
    );
    assert_eq!(
        column::<UInt64Array>(&decisions, "paragraphs_removed"),
        &removed,
        "{scope}"
    );
    assert_eq!(
        column::<StringArray>(&decisions, "representative_doc_id").null_count(),
        rows.len()
    );

    let documents = read(&run.join("documents.parquet"))?;
    let kept_ids: Vec<&str> = ids
        .iter()
        .zip(expected)
        .filter(|(_, e)| e.0)
        .map(|(id, _)| id.as_str())
        .collect();
    let kept_text: Vec<&str> = expected.iter().filter_map(|e| e.3).collect();
    assert_eq!(
        column::<StringArray>(&documents, "doc_id"),
        &StringArray::from(kept_ids)
    );
    assert_eq!(
        column::<StringArray>(&documents, "text"),
        &StringArray::from(kept_text),
        "{scope}"
    );
    assert_eq!(
        column::<StringArray>(&documents, "url").len(),
        documents.num_rows()
    );

    let audit = stats.audit.expect("audited run");
    assert_eq!(audit.false_positives, 0);
    assert_eq!(
        stats.rows.keys_checked - stats.rows.keys_repeated,
        audit.distinct_keys
    );
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    assert_eq!(manifest["rows"], json!(documents.num_rows()));
    assert_eq!(manifest["options"]["scope"], json!(scope.to_string()));
    Ok(())
}

#[test]
fn document_scope_drops_later_byte_identical_texts() -> Result<()> {
    check(
        BloomScope::Document,
        &[
            ("a", None),
            ("b", None),
            ("a", None),
            ("A", None),
            ("", None),
            ("", None),
        ],
        &[
            (true, None, 0, Some("a")),
            (true, None, 0, Some("b")),
            (false, Some("bloom_duplicate"), 0, None),
            (true, None, 0, Some("A")),
            (true, None, 0, Some("")),
            (false, Some("bloom_duplicate"), 0, None),
        ],
    )
}

#[test]
fn url_scope_keys_on_urls_and_passes_missing_ones() -> Result<()> {
    check(
        BloomScope::Url,
        &[
            ("x", Some("u")),
            ("y", Some("u")),
            ("z", None),
            ("z", None),
            ("w", Some("")),
            ("v", Some("")),
        ],
        &[
            (true, None, 0, Some("x")),
            (false, Some("bloom_duplicate"), 0, None),
            (true, None, 0, Some("z")),
            (true, None, 0, Some("z")),
            (true, None, 0, Some("w")),
            (true, None, 0, Some("v")),
        ],
    )
}

#[test]
fn paragraph_scope_edits_and_drops_separately() -> Result<()> {
    check(
        BloomScope::Paragraph,
        &[
            ("intro\n\nShare this", None),
            ("body\n\nShare this", None),
            ("Share this\n\nintro", None),
            ("\n \n", None),
            ("fresh\n\nfresh", None),
        ],
        &[
            (true, None, 0, Some("intro\n\nShare this")),
            (true, Some("bloom_paragraph_removed"), 1, Some("body")),
            (false, Some("bloom_duplicate"), 2, None),
            (true, None, 0, Some("\n \n")),
            (true, Some("bloom_paragraph_removed"), 1, Some("fresh")),
        ],
    )
}

#[test]
fn an_undersized_filter_fails_before_creating_a_run() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input");
    write_run(&input, &[("a", None)]).unwrap();
    let options = BloomOptions {
        filter_bytes: NonZeroUsize::new(16).unwrap(),
        ..BloomOptions::default()
    };
    let out = temp.path().join("out");
    let error = bloom_dedup(&input, &out, options, |_| {}).unwrap_err();
    assert!(format!("{error:#}").contains("got 16 bytes"), "{error:#}");
    assert!(!out.exists());
}

fn write_run(dir: &Path, rows: &[Row]) -> Result<()> {
    fs::create_dir(dir)?;
    let columns: [(&str, ArrayRef); 3] = [
        (
            "text",
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.0))),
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
                rows.iter().map(|r| r.1).collect::<Vec<_>>(),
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

fn read(path: &Path) -> Result<RecordBatch> {
    let reader = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?.build()?;
    let batches = reader.collect::<Result<Vec<_>, _>>()?;
    let schema = ParquetRecordBatchReaderBuilder::try_new(File::open(path)?)?
        .schema()
        .clone();
    Ok(arrow_select::concat::concat_batches(&schema, &batches)?)
}

fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> &'a T {
    batch
        .column_by_name(name)
        .unwrap()
        .as_any()
        .downcast_ref::<T>()
        .unwrap()
}
