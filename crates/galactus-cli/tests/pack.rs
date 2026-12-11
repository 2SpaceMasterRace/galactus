//! Run `galactus tokenize` then `galactus pack` through the binary.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use assert_cmd::cargo::cargo_bin_cmd;
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde_json::{Value, json};

/// A completed run holding `texts` as documents `d0`, `d1`, ….
fn write_run(dir: &Path, texts: &[String]) -> Result<()> {
    fs::create_dir(dir)?;
    let columns: [(&str, ArrayRef); 2] = [
        ("text", Arc::new(StringArray::from_iter_values(texts))),
        (
            "doc_id",
            Arc::new(StringArray::from_iter_values(
                (0..texts.len()).map(|row| format!("d{row}")),
            )),
        ),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let mut writer = ArrowWriter::try_new(
        File::create(dir.join("documents.parquet"))?,
        batch.schema(),
        None,
    )?;
    writer.write(&batch)?;
    writer.close()?;
    let manifest =
        json!({ "schema_version": 1, "documents": "documents.parquet", "rows": texts.len() });
    fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    Ok(())
}

fn only_run(parent: &Path) -> Result<PathBuf> {
    Ok(fs::read_dir(parent)?.next().unwrap()?.path())
}

#[test]
fn packs_a_tokenized_run() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let texts: Vec<String> = (0..120)
        .map(|i| "Packing keeps documents whole. ".repeat(1 + i % 9))
        .collect();
    write_run(&input, &texts)?;
    let encoded = temp.path().join("encoded");
    cargo_bin_cmd!("galactus")
        .env("GALACTUS_NO_CACHE", "1")
        .arg("tokenize")
        .arg(&input)
        .arg(&encoded)
        .args(["--vocab-size", "300"])
        .assert()
        .success();
    let packed = temp.path().join("packed");
    let output = cargo_bin_cmd!("galactus")
        .env("GALACTUS_NO_CACHE", "1")
        .arg("pack")
        .arg(only_run(&encoded)?)
        .arg(&packed)
        .args(["--seq-len", "64", "--open-sequences", "4"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains("Padding") && stdout.contains("sequences.parquet"),
        "{stdout}"
    );
    let run = only_run(&packed)?;
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    let stats: Value = serde_json::from_slice(&fs::read(run.join("stats.json"))?)?;
    assert_eq!(manifest["operation"], "pack");
    assert_eq!(stats["documents"], 120);
    assert_eq!(stats["seq_len"], 64);
    let rows =
        ParquetRecordBatchReaderBuilder::try_new(File::open(run.join("sequences.parquet"))?)?
            .metadata()
            .file_metadata()
            .num_rows();
    assert_eq!(Value::from(rows), stats["sequences"]);
    assert_eq!(manifest["rows"], stats["sequences"]);
    Ok(())
}

#[test]
fn rejects_a_run_that_is_not_tokenized() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &["text".to_owned()])?;
    let output = cargo_bin_cmd!("galactus")
        .env("GALACTUS_NO_CACHE", "1")
        .arg("pack")
        .arg(&input)
        .arg(temp.path().join("out"))
        .assert()
        .failure()
        .get_output()
        .clone();
    let stderr = String::from_utf8(output.stderr)?;
    assert!(
        stderr.contains("pack reads the output of `galactus tokenize`"),
        "{stderr}"
    );
    Ok(())
}
