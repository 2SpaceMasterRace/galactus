//! Run `galactus decontaminate` through the binary.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin_cmd;
use parquet::arrow::ArrowWriter;
use serde_json::{Value, json};

/// A completed run holding `texts` as documents `d0`, `d1`, ….
fn write_run(dir: &Path, texts: &[&str]) -> Result<()> {
    fs::create_dir(dir)?;
    let columns: [(&str, ArrayRef); 2] = [
        ("text", Arc::new(StringArray::from(texts.to_vec()))),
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

fn decontaminate(input: &Path, destination: &Path, benchmark_dir: &Path) -> Command {
    let mut command = cargo_bin_cmd!("galactus");
    command
        .env("GALACTUS_NO_CACHE", "1")
        .arg("decontaminate")
        .arg(input)
        .arg(destination)
        .arg("--benchmark-dir")
        .arg(benchmark_dir);
    command
}

#[test]
fn missing_benchmarks_say_how_to_fetch_them() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &["clean text"])?;
    let output = decontaminate(&input, &temp.path().join("out"), &temp.path().join("none"))
        .assert()
        .failure()
        .get_output()
        .clone();
    let stderr = String::from_utf8(output.stderr)?;
    assert!(
        stderr.contains("fetch them with scripts/fetch-benchmarks"),
        "{stderr}"
    );
    assert!(!temp.path().join("out").exists());
    Ok(())
}

/// Needs the pinned files: `GALACTUS_BENCHMARK_DIR`, else `data/demo/r5`.
#[test]
fn drops_a_quoted_gsm8k_question() -> Result<()> {
    let dir = std::env::var_os("GALACTUS_BENCHMARK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo/r5"));
    if !dir.join("gsm8k/test.parquet").exists() {
        eprintln!("skipped: no benchmark files in {}", dir.display());
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let quote = "Janet’s ducks lay 16 eggs per day. She eats three for breakfast every morning";
    write_run(&input, &["clean text", quote])?;
    let destination = temp.path().join("out");
    let output = decontaminate(&input, &destination, &dir)
        .args(["--benchmarks", "gsm8k"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains("Contaminated") && stdout.contains("gsm8k:test:0"),
        "{stdout}"
    );
    let run = fs::read_dir(&destination)?.next().unwrap()?.path();
    let stats: Value = serde_json::from_slice(&fs::read(run.join("stats.json"))?)?;
    assert_eq!(stats["rows_dropped"], 1);
    assert_eq!(stats["splits"][0]["records_matched"], 1);
    assert_eq!(stats["examples"][0]["text"], quote);
    Ok(())
}
