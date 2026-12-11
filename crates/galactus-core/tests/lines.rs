//! Remove lines repeated across documents, through a real run directory.

mod common;

use std::collections::HashMap;
use std::num::{NonZeroU64, NonZeroUsize};

use anyhow::Result;
use common::{kept, read, strings, text, write_run};
use galactus_core::{LinesOptions, line_dedup};
use proptest::prelude::*;

/// Run with every batch size in `[1, 3, 256]` and return the output text of
/// each input row (`None` when dropped). All batch sizes must agree.
fn run(texts: &[&str], max_repeats: u32, bucket_docs: u64) -> Result<Vec<Option<String>>> {
    let mut results = Vec::new();
    for batch_rows in [1, 3, 256] {
        let temp = tempfile::tempdir()?;
        let input = temp.path().join("input");
        let rows: Vec<_> = texts.iter().map(|t| text(t)).collect();
        write_run(&input, &rows)?;
        let options = LinesOptions {
            batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
            max_repeats,
            bucket_docs: NonZeroU64::new(bucket_docs).unwrap(),
        };
        let (out, _) = line_dedup(&input, &temp.path().join("out"), options, |_| {})?;
        let decisions = read(&out.join("decisions.parquet"))?;
        let mut documents = strings(&read(&out.join("documents.parquet"))?, "text").into_iter();
        let output: Vec<Option<String>> = kept(&decisions)
            .into_iter()
            .map(|k| if k { documents.next().unwrap() } else { None })
            .collect();
        results.push(output);
    }
    assert!(
        results.windows(2).all(|w| w[0] == w[1]),
        "batch sizes disagree on {texts:?}: {results:?}"
    );
    Ok(results.remove(0))
}

fn check(texts: &[&str], max_repeats: u32, bucket_docs: u64, expected: &[Option<&str>]) {
    let actual = run(texts, max_repeats, bucket_docs).unwrap();
    let expected: Vec<Option<String>> = expected.iter().map(|e| e.map(str::to_owned)).collect();
    assert_eq!(
        actual, expected,
        "input {texts:?}, max repeats {max_repeats}, bucket {bucket_docs}"
    );
}

#[test]
fn removes_lines_above_the_threshold_within_each_bucket() {
    // "nav" appears 3 times: above 2, so every copy goes.
    check(
        &["nav\nA", "nav\nB", "nav", "C"],
        2,
        100,
        &[Some("A"), Some("B"), None, Some("C")],
    );
    // Exactly at the threshold stays.
    check(
        &["nav\nA", "nav\nB"],
        2,
        100,
        &[Some("nav\nA"), Some("nav\nB")],
    );
    // Repeats inside one document count too.
    check(&["x\nx\nx\nkeep"], 2, 100, &[Some("keep")]);
    // Buckets of two rows: "nav" appears twice in each, never more.
    check(
        &["nav\nA", "nav\nB", "nav\nC", "nav\nD"],
        2,
        2,
        &[
            Some("nav\nA"),
            Some("nav\nB"),
            Some("nav\nC"),
            Some("nav\nD"),
        ],
    );
    // Blank lines are not lines; a document with none is kept as is.
    check(
        &["\n\n", " \n", "\n\n"],
        0,
        100,
        &[Some("\n\n"), Some(" \n"), Some("\n\n")],
    );
    // max_repeats 0 removes every line seen more than zero times: everything.
    check(&["a", "b"], 0, 100, &[None, None]);
}

/// Model: count lines per bucket, then rebuild each document from its kept lines.
fn model(texts: &[String], max_repeats: u32, bucket_docs: usize) -> Vec<Option<Vec<String>>> {
    let lines = |t: &str| -> Vec<String> {
        t.split('\n')
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect()
    };
    texts
        .chunks(bucket_docs)
        .flat_map(|bucket| {
            let mut counts: HashMap<String, u32> = HashMap::new();
            for t in bucket {
                for l in lines(t) {
                    *counts.entry(l).or_default() += 1;
                }
            }
            bucket
                .iter()
                .map(move |t| {
                    let all = lines(t);
                    let kept: Vec<String> = all
                        .iter()
                        .filter(|l| counts[*l] <= max_repeats)
                        .cloned()
                        .collect();
                    (all.is_empty() || !kept.is_empty()).then_some(kept)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn matches_the_bucket_count_model(
        texts in prop::collection::vec(
            prop::collection::vec(prop::sample::select(vec!["a", "b", "c", "d e", " "]), 0..4)
                .prop_map(|lines| lines.join("\n")),
            0..9,
        ),
        max_repeats in 0_u32..4,
        bucket_docs in 1_usize..6,
    ) {
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let actual = run(&refs, max_repeats, bucket_docs as u64).unwrap();
        let actual: Vec<Option<Vec<String>>> = actual
            .iter()
            .map(|t| t.as_ref().map(|t| {
                t.split('\n').filter(|l| !l.trim().is_empty()).map(str::to_owned).collect()
            }))
            .collect();
        prop_assert_eq!(actual, model(&texts, max_repeats, bucket_docs), "input {:?}", texts);
    }
}
