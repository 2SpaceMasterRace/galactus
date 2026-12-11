//! Decontamination through real run directories.
//!
//! Matching itself is tested against a brute-force model in the kernel
//! crate. Here: planted benchmark text in a run, the output files, and the
//! error contract. Tests that need the pinned benchmark files read them from
//! `GALACTUS_BENCHMARK_DIR`, else the workspace's `data/demo/r5`, and are
//! skipped when neither exists (fetch with `scripts/fetch-benchmarks`).

mod common;

use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::Result;
use arrow_array::{UInt32Array, UInt64Array};
use common::{column, kept, read, strings, text, write_run};
use galactus_core::{Benchmark, DecontaminateError, DecontaminateOptions, decontaminate};

/// GSM8K test row 0, in pieces.
const QUESTION_HEAD: &str = "JANET'S DUCKS LAY 16 EGGS PER DAY. She eats three for breakfast every morning and bakes muffins";
/// 12 words: one short of a 13-gram.
const BELOW_N: &str = "Janet’s ducks lay 16 eggs per day. She eats three for";
const NUMBER_CHANGED: &str =
    "Janet’s ducks lay 17 eggs per day. She eats three for breakfast every morning";
/// The last 8 words of the question and first 5 of the answer: 13 words.
const QUESTION_TO_ANSWER: &str =
    "she make every day at the farmers' market? Janet sells 16 - 3 - 4";

fn benchmark_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("GALACTUS_BENCHMARK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo/r5"));
    if dir.join("gsm8k/test.parquet").exists() {
        Some(dir)
    } else {
        eprintln!("skipped: no benchmark files in {}", dir.display());
        None
    }
}

fn options(benchmark_dir: PathBuf, batch_rows: usize) -> DecontaminateOptions {
    DecontaminateOptions {
        benchmarks: vec![Benchmark::Gsm8k],
        benchmark_dir,
        batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
        ..DecontaminateOptions::default()
    }
}

/// `(doc_id, benchmark:split:record, matched text)` for every match row.
fn matches(run: &Path, texts: &[&str]) -> Result<Vec<(String, String, String)>> {
    let batch = read(&run.join("matches.parquet"))?;
    let ids = strings(&batch, "doc_id");
    let benchmarks = strings(&batch, "benchmark");
    let splits = strings(&batch, "split");
    let records = column::<UInt32Array>(&batch, "record");
    let starts = column::<UInt64Array>(&batch, "start");
    let ends = column::<UInt64Array>(&batch, "end");
    Ok((0..batch.num_rows())
        .map(|row| {
            let id = ids[row].clone().unwrap();
            let doc: usize = id[1..].parse().unwrap();
            let span = starts.value(row) as usize..ends.value(row) as usize;
            (
                id,
                format!(
                    "{}:{}:{}",
                    benchmarks[row].as_deref().unwrap(),
                    splits[row].as_deref().unwrap(),
                    records.value(row)
                ),
                texts[doc][span].to_owned(),
            )
        })
        .collect())
}

#[test]
fn drops_planted_benchmark_text_with_its_spans() -> Result<()> {
    let Some(dir) = benchmark_dir() else {
        return Ok(());
    };
    let planted = format!("Quiz time! {QUESTION_HEAD} -- answer below.");
    let texts = [
        "The weather in Lisbon was mild all week.",
        planted.as_str(),
        BELOW_N,
        NUMBER_CHANGED,
        QUESTION_TO_ANSWER,
    ];
    let expected = [
        ("d1", "gsm8k:test:0", QUESTION_HEAD),
        ("d4", "gsm8k:test:0", QUESTION_TO_ANSWER),
    ];
    for batch_rows in [1, 3, 256] {
        let temp = tempfile::tempdir()?;
        let input = temp.path().join("input");
        write_run(&input, &texts.map(text))?;
        let (run, stats) = decontaminate(
            &input,
            temp.path(),
            options(dir.clone(), batch_rows),
            |_| {},
        )
        .map_err(anyhow::Error::from)?;
        let found = matches(&run, &texts)?;
        let found: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        assert_eq!(found, expected, "batch rows {batch_rows}");
        let decisions = read(&run.join("decisions.parquet"))?;
        assert_eq!(kept(&decisions), [true, false, true, true, false]);
        assert_eq!(
            strings(&decisions, "reason"),
            [
                None,
                Some("contaminated".into()),
                None,
                None,
                Some("contaminated".into())
            ]
        );
        assert_eq!(
            strings(&read(&run.join("documents.parquet"))?, "doc_id"),
            [Some("d0".into()), Some("d2".into()), Some("d3".into())]
        );
        let split = &stats.splits[0];
        assert_eq!(
            (
                split.records,
                split.empty_records,
                split.records_matched,
                split.documents
            ),
            (1_319, 0, 1, 2)
        );
        assert_eq!((stats.rows.rows_contaminated, stats.rows.matches), (2, 2));
    }
    Ok(())
}

#[test]
fn keep_contaminated_tags_without_dropping() -> Result<()> {
    let Some(dir) = benchmark_dir() else {
        return Ok(());
    };
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &[text("clean text"), text(QUESTION_TO_ANSWER)])?;
    let options = DecontaminateOptions {
        keep_contaminated: true,
        ..options(dir, 256)
    };
    let (run, stats) =
        decontaminate(&input, temp.path(), options, |_| {}).map_err(anyhow::Error::from)?;
    let decisions = read(&run.join("decisions.parquet"))?;
    assert_eq!(kept(&decisions), [true, true]);
    assert_eq!(
        strings(&decisions, "reason"),
        [None, Some("contaminated".into())]
    );
    assert_eq!((stats.rows.rows_kept, stats.rows.rows_contaminated), (2, 1));
    Ok(())
}

#[test]
fn too_small_an_index_is_its_own_error() -> Result<()> {
    let Some(dir) = benchmark_dir() else {
        return Ok(());
    };
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &[text("clean text")])?;
    let options = DecontaminateOptions {
        max_ngrams: NonZeroUsize::new(10).unwrap(),
        ..options(dir, 256)
    };
    match decontaminate(&input, temp.path(), options, |_| {}) {
        Err(DecontaminateError::IndexFull(full)) => assert_eq!(full.limit, 10),
        other => panic!("expected IndexFull, got {other:?}"),
    }
    Ok(())
}

/// The error variant and full message of a failed run on one clean document.
fn failure(setup: impl FnOnce(&Path, &mut DecontaminateOptions)) -> (String, String) {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input");
    write_run(&input, &[text("clean text")]).unwrap();
    let mut options = options(temp.path().join("benchmarks"), 256);
    setup(temp.path(), &mut options);
    let error = decontaminate(&input, &temp.path().join("out"), options, |_| {}).unwrap_err();
    let variant = format!("{error:?}");
    let variant = variant[..variant.find('(').unwrap()].to_owned();
    let message = format!("{:#}", anyhow::Error::from(error));
    assert!(
        !temp.path().join("out").exists(),
        "a failed run must not leave output: {message}"
    );
    (variant, message)
}

#[test]
fn errors_name_what_to_fix() {
    let check = |setup: &dyn Fn(&Path, &mut DecontaminateOptions), variant: &str, text: &str| {
        let (actual, message) = failure(setup);
        assert_eq!(actual, variant, "{message}");
        assert!(message.contains(text), "{message:?} lacks {text:?}");
    };
    check(
        &|_, o| o.benchmarks.clear(),
        "Input",
        "select at least one benchmark",
    );
    check(
        &|_, o| o.benchmarks = vec![Benchmark::Gsm8k, Benchmark::Gsm8k],
        "Input",
        "gsm8k was selected twice",
    );
    check(
        &|_, _| {},
        "Benchmarks",
        "fetch them with scripts/fetch-benchmarks",
    );
    check(
        &|root, _| {
            fs::create_dir_all(root.join("benchmarks/gsm8k")).unwrap();
            fs::write(root.join("benchmarks/gsm8k/test.parquet"), "edited").unwrap();
        },
        "Benchmarks",
        "does not match the pinned",
    );
}

#[test]
fn a_missing_run_is_an_input_error() {
    let temp = tempfile::tempdir().unwrap();
    let error = decontaminate(
        &temp.path().join("absent"),
        temp.path(),
        DecontaminateOptions::default(),
        |_| {},
    )
    .unwrap_err();
    assert!(matches!(error, DecontaminateError::Input(_)), "{error:?}");
}
