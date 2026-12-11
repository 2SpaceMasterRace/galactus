//! Run `galactus tokenize` through the binary.

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use assert_cmd::cargo::cargo_bin_cmd;
use parquet::arrow::ArrowWriter;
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

#[test]
fn trains_encodes_and_publishes_a_run() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let texts: Vec<String> = (0..200)
        .map(|i| {
            format!(
                "Document {i} talks about data, tokens and the number {}.",
                i * 37
            )
        })
        .collect();
    write_run(&input, &texts)?;
    let destination = temp.path().join("out");
    let output = cargo_bin_cmd!("galactus")
        .env("GALACTUS_NO_CACHE", "1")
        .arg("tokenize")
        .arg(&input)
        .arg(&destination)
        .args(["--vocab-size", "300", "--held-out", "0.1"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains("Tokens/byte") && stdout.contains("tokenizer.json"),
        "{stdout}"
    );
    let run = fs::read_dir(&destination)?.next().unwrap()?.path();
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    assert_eq!(manifest["operation"], "tokenize");
    assert_eq!(manifest["rows"], 200);
    let stats: Value = serde_json::from_slice(&fs::read(run.join("stats.json"))?)?;
    assert_eq!(stats["vocab_size"], 300);
    assert_eq!(stats["round_trip_failures"], 0);
    assert!(run.join("tokens.parquet").exists());
    Ok(())
}

#[test]
fn rejects_training_flags_with_an_existing_tokenizer() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let output = cargo_bin_cmd!("galactus")
        .arg("tokenize")
        .arg(temp.path().join("in"))
        .arg(temp.path().join("out"))
        .args(["--tokenizer", "t.json", "--vocab-size", "1000"])
        .assert()
        .failure()
        .get_output()
        .clone();
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    Ok(())
}
