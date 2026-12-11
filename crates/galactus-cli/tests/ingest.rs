//! Run the Galactus CLI against local Parquet files.

use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use arrow_array::{
    ArrayRef, Float64Array, Int64Array, ListArray, RecordBatch, StringArray, StructArray,
    UInt64Array,
};
use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin_cmd;
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde_json::{Value, json};

fn write_shard(path: &Path, text: [&str; 3]) -> Result<()> {
    let columns: [(&str, ArrayRef); 9] = [
        ("text", Arc::new(StringArray::from(text.to_vec()))),
        ("id", Arc::new(StringArray::from(vec!["a", "b", "c"]))),
        (
            "dump",
            Arc::new(StringArray::from(vec!["CC-MAIN-2024-51"; 3])),
        ),
        (
            "url",
            Arc::new(StringArray::from(vec!["https://example.org/"; 3])),
        ),
        ("date", Arc::new(StringArray::from(vec!["2024-12-01"; 3]))),
        (
            "file_path",
            Arc::new(StringArray::from(vec!["crawl/a.warc.gz"; 3])),
        ),
        ("language", Arc::new(StringArray::from(vec!["en"; 3]))),
        ("language_score", Arc::new(Float64Array::from(vec![0.9; 3]))),
        ("token_count", Arc::new(Int64Array::from(vec![1; 3]))),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let mut writer = ArrowWriter::try_new(File::create(path)?, batch.schema(), None)?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(())
}

/// Default test command: isolated from any developer result cache.
fn galactus_cmd() -> Command {
    let mut command = cargo_bin_cmd!("galactus");
    command.env("GALACTUS_NO_CACHE", "1");
    command.env_remove("GALACTUS_CACHE_DIR");
    command
}

fn ingest(input: &Path, output: &Path) -> Command {
    let mut command = galactus_cmd();
    command.arg("ingest").arg(input).arg("--output").arg(output);
    command
}

fn check_table_row(stdout: &str, expected: &[&str]) {
    assert!(
        stdout.lines().any(|line| {
            line.strip_prefix('│')
                .and_then(|row| row.strip_suffix('│'))
                .is_some_and(|row| row.split('│').map(str::trim).eq(expected.iter().copied()))
        }),
        "expected the table row {expected:?} in:\n{stdout}"
    );
}

fn check_metrics(stdout: &str, expected: &[(&str, &str)]) {
    for &(label, value) in expected {
        check_table_row(stdout, &[label, value]);
    }
}

fn write_text_run(input: &Path, texts: &[Option<&str>]) -> Result<()> {
    fs::create_dir(input)?;
    let columns: [(&str, ArrayRef); 2] = [
        (
            "doc_id",
            Arc::new(StringArray::from_iter_values(
                (0..texts.len()).map(|row| format!("source-{row}")),
            )),
        ),
        ("text", Arc::new(StringArray::from(texts.to_vec()))),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let mut writer = ArrowWriter::try_new(
        File::create(input.join("documents.parquet"))?,
        batch.schema(),
        None,
    )?;
    writer.write(&batch)?;
    writer.close()?;
    fs::write(
        input.join("manifest.json"),
        serde_json::to_vec(&json!({
            "schema_version": 1, "documents": "documents.parquet", "rows": texts.len(),
        }))?,
    )?;
    Ok(())
}

#[test]
fn filters_source_code_with_only_the_selected_rule() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let destination = temp.path().join("filtered");
    let retained = "fn main() {\n    println!(\"héllo\");\n}";
    write_text_run(
        &input,
        &[Some(retained), Some("# export\n# export"), Some("x = 1")],
    )?;

    let assertion = galactus_cmd()
        .arg("filter")
        .arg(&input)
        .arg(&destination)
        .args(["--rules", "dup-line-frac-v1", "--audit"])
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assertion.get_output().stdout)?;
    check_metrics(stdout, &[("Read", "3"), ("Kept", "2"), ("Dropped", "1")]);
    check_table_row(stdout, &["#", "Rule", "Input", "Dropped", "Remaining"]);
    check_table_row(stdout, &["0", "dup-line-frac-v1", "3", "1", "2"]);
    assert!(stdout.contains("├───┼"), "{stdout}");
    assert!(!stdout.contains('\u{1b}'), "{stdout}");
    let output = fs::read_dir(destination)?.next().unwrap()?.path();
    let read = |name: &str| -> Result<RecordBatch> {
        let file = File::open(output.join(name))?;
        Ok(ParquetRecordBatchReaderBuilder::try_new(file)?
            .build()?
            .next()
            .unwrap()?)
    };
    let documents = read("documents.parquet")?;
    let decisions = read("decisions.parquet")?;
    assert_eq!(documents.num_rows(), 2);
    let texts = documents.column_by_name("text").unwrap();
    let texts = texts.as_any().downcast_ref::<StringArray>().unwrap();
    assert_eq!(
        texts.iter().collect::<Vec<_>>(),
        [Some(retained), Some("x = 1")]
    );
    let reasons = decisions.column_by_name("reason").unwrap();
    let reasons = reasons.as_any().downcast_ref::<StringArray>().unwrap();
    assert_eq!(
        reasons.iter().collect::<Vec<_>>(),
        [None, Some("dup-line-frac-v1"), None]
    );
    let scores = decisions.column_by_name("rule_scores").unwrap();
    let scores = scores.as_any().downcast_ref::<ListArray>().unwrap();
    let scores = scores.value(1);
    let scores = scores.as_any().downcast_ref::<StructArray>().unwrap();
    let measured = ["numerator", "denominator"].map(|name| {
        scores
            .column_by_name(name)
            .unwrap()
            .as_any()
            .downcast_ref::<UInt64Array>()
            .unwrap()
            .value(0)
    });
    assert_eq!(
        measured,
        [1, 2],
        "one of the duplicate source's two lines repeats"
    );
    let stats: Value = serde_json::from_slice(&fs::read(output.join("stats.json"))?)?;
    assert_eq!(stats["funnel"][0]["dropped"], 1);
    assert_eq!(stats["funnel"][0]["remaining"], 2);
    Ok(())
}

#[test]
fn quality_filter_does_not_publish_after_a_later_batch_fails() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let destination = temp.path().join("filtered");
    write_text_run(&input, &[Some("x = 1"), None])?;
    let assertion = galactus_cmd()
        .arg("filter")
        .arg(&input)
        .arg(&destination)
        .args(["--rules", "dup-line-frac-v1", "--batch-rows", "1"])
        .assert()
        .code(1);
    let stderr = std::str::from_utf8(&assertion.get_output().stderr)?;
    assert!(stderr.contains("null text at document row 1"), "{stderr}");
    let output = fs::read_dir(destination)?.next().unwrap()?.path();
    assert!(
        output.join("documents.parquet").is_file(),
        "writing had started"
    );
    assert!(
        !output.join("manifest.json").exists(),
        "failed run was published"
    );
    let events = fs::read_to_string(output.join("events.jsonl"))?;
    assert!(events.contains("stage_failed"), "{events}");
    assert!(!events.contains("stage_finished"), "{events}");
    Ok(())
}

#[test]
fn filter_reuses_cached_result_across_destinations() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let cache = temp.path().join("cache");
    write_text_run(&input, &[Some("x = 1"), Some("# export\n# export")])?;
    let run_filter = |destination: &Path, extra: &[&str]| -> Result<String> {
        let assert = cargo_bin_cmd!("galactus")
            .arg("filter")
            .arg(&input)
            .arg(destination)
            .args(["--rules", "dup-line-frac-v1"])
            .args(extra)
            .env("GALACTUS_CACHE_DIR", &cache)
            .env_remove("GALACTUS_NO_CACHE")
            .assert()
            .success();
        Ok(String::from_utf8(assert.get_output().stdout.clone())?)
    };

    let first = temp.path().join("first");
    let stdout = run_filter(&first, &[])?;
    check_table_row(&stdout, &["Cache", "miss"]);
    assert_eq!(fs::read_dir(&first)?.count(), 1);

    let second = temp.path().join("second");
    let stdout = run_filter(&second, &[])?;
    check_table_row(&stdout, &["Cache", "hit"]);
    assert!(!second.exists(), "a hit creates nothing at the destination");

    let third = temp.path().join("third");
    let stdout = run_filter(&third, &["--no-cache"])?;
    check_table_row(&stdout, &["Cache", "miss"]);
    assert_eq!(fs::read_dir(&third)?.count(), 1);

    let assert = cargo_bin_cmd!("galactus")
        .arg("cache")
        .arg("list")
        .env("GALACTUS_CACHE_DIR", &cache)
        .env_remove("GALACTUS_NO_CACHE")
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
    assert!(stdout.contains("Result cache"), "{stdout}");
    assert!(stdout.contains("filter"), "{stdout}");
    assert!(cache.join("history.jsonl").is_file());

    let assert = cargo_bin_cmd!("galactus")
        .args(["cache", "prune", "--max-mib", "0"])
        .env("GALACTUS_CACHE_DIR", &cache)
        .env_remove("GALACTUS_NO_CACHE")
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
    check_table_row(stdout, &["Removed", "1"]);
    Ok(())
}

#[test]
fn ingests_the_requested_prefix() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("shard.parquet");
    let output = temp.path().join("run");
    write_shard(&input, ["seed", "second", "third"])?;

    let assert = ingest(&input, &output)
        .args(["--batch-rows", "1", "--limit", "2"])
        .env("CLICOLOR_FORCE", "1")
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
    check_metrics(stdout, &[("Read", "2")]);
    assert!(!stdout.contains('\u{1b}'), "{stdout}");

    let manifest: Value = serde_json::from_slice(&fs::read(output.join("manifest.json"))?)?;
    let stats: Value = serde_json::from_slice(&fs::read(output.join("stats.json"))?)?;
    assert_eq!(manifest["rows"], json!(2));
    assert_eq!(manifest["batch_rows"], json!(1));
    assert_eq!(stats["input_rows"], json!(3));
    assert_eq!(stats["rows_written"], json!(2));
    assert_eq!(stats["text_bytes"], json!(10));
    assert!(output.join("documents.parquet").is_file());
    assert!(output.join("events.jsonl").is_file());
    Ok(())
}

#[test]
fn rejects_a_zero_batch_size_before_opening_the_source() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("missing.parquet");
    let output = temp.path().join("run");

    let assert = ingest(&input, &output)
        .args(["--batch-rows", "0"])
        .assert()
        .code(2)
        .stdout("");
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(stderr.contains("--batch-rows"), "{stderr}");
    assert!(!output.exists());
    Ok(())
}

#[test]
fn reports_unreadable_parquet_without_publishing_a_run() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("truncated.parquet");
    let output = temp.path().join("run");
    fs::write(&input, b"PAR1")?;

    let assert = ingest(&input, &output).assert().code(1).stdout("");
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(stderr.contains("truncated.parquet"), "{stderr}");
    assert!(stderr.contains("read Parquet metadata"), "{stderr}");
    assert!(!output.join("manifest.json").exists());
    Ok(())
}

#[test]
fn leaves_existing_output_untouched() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("shard.parquet");
    let output = temp.path().join("existing");
    write_shard(&input, ["seed", "second", "third"])?;
    fs::create_dir(&output)?;
    let manifest = output.join("manifest.json");
    fs::write(&manifest, b"existing run\n")?;

    let assert = ingest(&input, &output).assert().code(1).stdout("");
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(stderr.contains("create new run directory"), "{stderr}");
    assert_eq!(fs::read(manifest)?, b"existing run\n");
    assert!(!output.join("documents.parquet").exists());
    Ok(())
}

#[test]
fn ingests_multiple_inputs_in_order_into_fresh_runs() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let first = temp.path().join("first.parquet");
    let second = temp.path().join("second.parquet");
    let parent = temp.path().join("runs");
    write_shard(&first, ["seed", "second", "third"])?;
    write_shard(&second, ["other", "later", "last"])?;
    fs::create_dir(&parent)?;

    for _ in 0..2 {
        let assert = galactus_cmd()
            .arg("ingest")
            .arg(&first)
            .arg(&second)
            .arg(&parent)
            .args(["--limit", "4"])
            .assert()
            .success();
        let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
        check_metrics(stdout, &[("Read", "4")]);
    }

    let runs = fs::read_dir(&parent)?.collect::<std::io::Result<Vec<_>>>()?;
    assert_eq!(runs.len(), 2);
    for run in runs {
        let path = run.path();
        let manifest: Value = serde_json::from_slice(&fs::read(path.join("manifest.json"))?)?;
        assert_eq!(manifest["rows"], json!(4));
        assert_eq!(manifest["sources"][0]["path"], json!(first));
        assert_eq!(manifest["sources"][1]["path"], json!(second));

        let mut reader =
            ParquetRecordBatchReaderBuilder::try_new(File::open(path.join("documents.parquet"))?)?
                .build()?;
        let batch = reader.next().transpose()?.expect("four output rows");
        let text = StringArray::from(vec!["seed", "second", "third", "other"]);
        let ordinals = UInt64Array::from(vec![0, 1, 2, 0]);
        assert_eq!(batch.column_by_name("text").unwrap().as_ref(), &text);
        assert_eq!(
            batch.column_by_name("source_row").unwrap().as_ref(),
            &ordinals
        );
        let first_id = manifest["sources"][0]["sha256"].as_str().unwrap();
        let second_id = manifest["sources"][1]["sha256"].as_str().unwrap();
        let ids = StringArray::from(vec![
            format!("sha256:{first_id}:0"),
            format!("sha256:{first_id}:1"),
            format!("sha256:{first_id}:2"),
            format!("sha256:{second_id}:0"),
        ]);
        assert_eq!(batch.column_by_name("doc_id").unwrap().as_ref(), &ids);
        assert!(reader.next().is_none());
    }
    Ok(())
}

#[test]
fn dedup_exact_accepts_an_ingest_run_and_does_not_publish_on_capacity_error() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("shard.parquet");
    let ingested = temp.path().join("ingested");
    let completed = temp.path().join("dedup");
    let failed = temp.path().join("failed");
    write_shard(&input, ["repeat", "Repeat", "repeat"])?;
    ingest(&input, &ingested).assert().success();

    let assert = galactus_cmd()
        .args(["dedup", "exact"])
        .arg(&ingested)
        .arg(&completed)
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
    check_metrics(
        stdout,
        &[("Read", "3"), ("Kept", "2"), ("Dropped", "1 (33.3333%)")],
    );
    let run = fs::read_dir(&completed)?
        .next()
        .expect("one dedup run")?
        .path();
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    assert_eq!(manifest["rows"], json!(2));
    assert_eq!(manifest["decisions"], json!("decisions.parquet"));

    let assert = galactus_cmd()
        .args(["dedup", "exact"])
        .arg(&ingested)
        .arg(&failed)
        .args(["--max-entries", "1", "--batch-rows", "1"])
        .assert()
        .code(1)
        .stdout("");
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(stderr.contains("index reached --max-entries=1"), "{stderr}");
    let run = fs::read_dir(&failed)?
        .next()
        .expect("one failed run")?
        .path();
    assert!(!run.join("manifest.json").exists());
    Ok(())
}

#[test]
fn dedup_bloom_url_and_lines_publish_runs_and_reject_a_zero_filter() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("shard.parquet");
    let ingested = temp.path().join("ingested");
    write_shard(&input, ["intro\nfooter", "body\nfooter", "intro\nfooter"])?;
    ingest(&input, &ingested).assert().success();

    let dedup = |method: &str, out: &str, flags: &[&str]| -> Result<(String, Value)> {
        let completed = temp.path().join(out);
        let assert = galactus_cmd()
            .args(["dedup", method])
            .arg(&ingested)
            .arg(&completed)
            .args(flags)
            .assert()
            .success();
        let stdout = String::from_utf8(assert.get_output().stdout.clone())?;
        let run = fs::read_dir(&completed)?.next().expect("one run")?.path();
        let manifest = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
        Ok((stdout, manifest))
    };

    let (stdout, manifest) = dedup(
        "bloom",
        "bloom",
        &["--filter-mib", "1", "--count-false-positives"],
    )?;
    check_metrics(
        &stdout,
        &[
            ("Read", "3"),
            ("Kept", "2"),
            ("Dropped", "1"),
            ("Measured FP", "0.0000% (0)"),
        ],
    );
    assert_eq!(
        (&manifest["operation"], &manifest["rows"]),
        (&json!("bloom"), &json!(2))
    );

    let (stdout, manifest) = dedup("lines", "lines", &["--max-repeats", "2"])?;
    check_metrics(
        &stdout,
        &[
            ("Read", "3"),
            ("Kept", "3"),
            ("Dropped", "0"),
            ("Edited", "3"),
            ("Lines", "6"),
            ("Lines removed", "3"),
        ],
    );
    assert_eq!(manifest["options"]["max_repeats"], json!(2));

    // Every fixture row shares one URL and date: the first copy stays.
    let (stdout, manifest) = dedup("url", "url", &[])?;
    check_metrics(
        &stdout,
        &[
            ("Read", "3"),
            ("Kept", "1"),
            ("Dropped", "2"),
            ("URLs", "1"),
        ],
    );
    assert_eq!(manifest["operation"], json!("url"));

    let assert = galactus_cmd()
        .args(["dedup", "bloom"])
        .arg(&ingested)
        .arg(temp.path().join("never"))
        .args(["--filter-mib", "0"])
        .assert()
        .code(1);
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(
        stderr.contains("--filter-mib must be at least 1"),
        "{stderr}"
    );
    assert!(!temp.path().join("never").exists());
    Ok(())
}

#[test]
fn dedup_minhash_keeps_the_smallest_id_and_rejects_a_bad_threshold() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("shard.parquet");
    let ingested = temp.path().join("ingested");
    let completed = temp.path().join("minhash");
    write_shard(&input, ["intro\nfooter", "body\nfooter", "Intro, footer!"])?;
    ingest(&input, &ingested).assert().success();

    let assert = galactus_cmd()
        .args(["dedup", "minhash"])
        .arg(&ingested)
        .arg(&completed)
        .args([
            "--shingle-words",
            "2",
            "--threads",
            "2",
            "--sample-pairs",
            "5",
        ])
        .assert()
        .success();
    let stdout = std::str::from_utf8(&assert.get_output().stdout)?;
    check_metrics(
        stdout,
        &[
            ("Read", "3"),
            ("Kept", "2"),
            ("Dropped", "1"),
            ("Clusters", "1"),
        ],
    );
    let run = fs::read_dir(&completed)?.next().expect("one run")?.path();
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    assert_eq!(manifest["pairs"], json!("pairs.parquet"));
    assert!(run.join("pairs.parquet").exists());

    let assert = galactus_cmd()
        .args(["dedup", "minhash"])
        .arg(&ingested)
        .arg(temp.path().join("never"))
        .args(["--threshold", "1.5"])
        .assert()
        .code(1);
    let stderr = std::str::from_utf8(&assert.get_output().stderr)?;
    assert!(
        stderr.contains("--threshold must be between 0 and 1"),
        "{stderr}"
    );
    assert!(!temp.path().join("never").exists());
    Ok(())
}
