//! Run Bloom dedup over a real run directory.

mod common;

use std::fs;
use std::num::NonZeroUsize;

use anyhow::Result;
use common::{Row, kept, read, strings, text, write_run};
use galactus_core::{BloomOptions, bloom_dedup};
use serde_json::{Value, json};

/// Run with two-row batches and an audit, then compare each row's kept flag
/// and the kept texts.
fn check(rows: &[Row], expected: &[bool]) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, rows)?;
    let options = BloomOptions {
        batch_rows: NonZeroUsize::new(2).unwrap(),
        filter_bytes: NonZeroUsize::new(1 << 20).unwrap(),
        audit: true,
    };
    let (run, stats) = bloom_dedup(&input, &temp.path().join("out"), options, |_| {})?;
    let texts: Vec<&str> = rows.iter().map(|r| r.text).collect();

    let decisions = read(&run.join("decisions.parquet"))?;
    assert_eq!(kept(&decisions), expected, "input {texts:?}");
    let reasons: Vec<Option<String>> = expected
        .iter()
        .map(|&k| (!k).then(|| "bloom_duplicate".to_owned()))
        .collect();
    assert_eq!(strings(&decisions, "reason"), reasons, "input {texts:?}");
    assert!(
        strings(&decisions, "representative_doc_id")
            .iter()
            .all(Option::is_none)
    );

    let documents = read(&run.join("documents.parquet"))?;
    let kept_text: Vec<Option<String>> = texts
        .iter()
        .zip(expected)
        .filter(|(_, k)| **k)
        .map(|(t, _)| Some((*t).to_owned()))
        .collect();
    assert_eq!(strings(&documents, "text"), kept_text, "input {texts:?}");

    let audit = stats.audit.expect("audited run");
    assert_eq!(audit.false_positives, 0);
    assert_eq!(stats.rows.rows_kept, audit.distinct_keys);
    let manifest: Value = serde_json::from_slice(&fs::read(run.join("manifest.json"))?)?;
    assert_eq!(manifest["rows"], json!(documents.num_rows()));
    assert_eq!(manifest["operation"], json!("bloom"));
    Ok(())
}

#[test]
fn drops_later_byte_identical_texts() -> Result<()> {
    check(&[], &[])?;
    check(&[text("a")], &[true])?;
    check(
        &[
            text("a"),
            text("b"),
            text("a"),
            text("A"),
            text(""),
            text(""),
        ],
        &[true, true, false, true, true, false],
    )?;
    check(&[text("x\n"), text("x"), text("x\n")], &[true, true, false])
}

#[test]
fn an_undersized_filter_fails_before_creating_a_run() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input");
    write_run(&input, &[text("a")]).unwrap();
    let options = BloomOptions {
        filter_bytes: NonZeroUsize::new(16).unwrap(),
        ..BloomOptions::default()
    };
    let out = temp.path().join("out");
    let error = bloom_dedup(&input, &out, options, |_| {}).unwrap_err();
    assert!(format!("{error:#}").contains("got 16 bytes"), "{error:#}");
    assert!(!out.exists());
}
