//! Benchmark n-gram matching against hand cases and a brute-force model.

use std::num::NonZeroUsize;

use galactus_kernels::{Match, NgramIndex, Words};
use proptest::prelude::*;

fn index(n: usize, records: &[&str]) -> NgramIndex {
    NgramIndex::build(
        NonZeroUsize::new(n).unwrap(),
        records.iter().copied(),
        1 << 20,
    )
    .unwrap()
}

/// Find `records` (n-word runs) in `text` and compare `(record, matched
/// text)` pairs in order.
fn check(n: usize, records: &[&str], text: &str, expected: &[(u32, &str)]) {
    let mut matches = Vec::new();
    index(n, records).find(text, &mut Words::default(), &mut matches);
    let actual: Vec<(u32, &str)> = matches
        .iter()
        .map(|m| (m.record, &text[m.start..m.end]))
        .collect();
    assert_eq!(
        actual, expected,
        "n {n}\nrecords {records:?}\ntext {text:?}"
    );
}

#[test]
fn normalized_matches() {
    let eiffel = "The Eiffel Tower is in Paris.";
    check(
        3,
        &[eiffel],
        "Fact: THE eiffel-tower, is in PARÍS!",
        &[(0, "THE eiffel-tower, is in PARÍS")],
    );
    check(
        3,
        &[eiffel],
        "The Eiffel Tower is tall",
        &[(0, "The Eiffel Tower is")],
    );
    check(3, &[eiffel], "The Eiffel Tower", &[(0, "The Eiffel Tower")]);
    check(3, &[eiffel], "The Eiffel", &[]);
    check(
        3,
        &[eiffel],
        "The Louvre is in Paris",
        &[(0, "is in Paris")],
    );
    check(3, &[eiffel], "Tower the Eiffel; in is Paris", &[]);
    check(3, &[eiffel], "", &[]);
}

#[test]
fn digits_are_kept_and_numbers_alone_never_match() {
    let gsm = "Tom buys 12 apples for 3.50 dollars";
    check(
        4,
        &[gsm],
        "tom buys 12 apples",
        &[(0, "tom buys 12 apples")],
    );
    check(
        4,
        &[gsm],
        "tom buys 13 apples for 3.50 dollars",
        &[(0, "apples for 3.50 dollars")],
    );
    check(3, &[gsm], "tom buys 13 apples", &[]);
    check(2, &["1 2 3 and"], "1 2 3", &[]);
    check(2, &["1 2 3 and"], "x 3 and", &[(0, "3 and")]);
}

#[test]
fn runs_never_cross_records() {
    check(4, &["a b c", "d e f"], "a b c d e f", &[]);
    check(
        3,
        &["a b c", "d e f"],
        "a b c d e f",
        &[(0, "a b c"), (1, "d e f")],
    );
}

#[test]
fn shared_runs_report_every_record_and_spans_merge() {
    let records = [
        "which of the following is true",
        "which of the following is false",
    ];
    check(
        3,
        &records,
        "So: which of the following is",
        &[
            (0, "which of the following is"),
            (1, "which of the following is"),
        ],
    );
    check(
        3,
        &["a b c d e f g"],
        "a b c x x e f g",
        &[(0, "a b c"), (0, "e f g")],
    );
    check(
        3,
        &["a b c d e f g"],
        "a b c d e f g",
        &[(0, "a b c d e f g")],
    );
}

#[test]
fn spans_are_bytes_of_the_original_text() {
    check(2, &["naïve café"], "— Naïve  Café —", &[(0, "Naïve  Café")]);
    check(2, &["日本 語"], "x 日本、語 y", &[(0, "日本、語")]);
}

#[test]
fn short_and_letterless_records_are_counted_empty() {
    let index = index(3, &["one two", "1 2 3 4", "one two three"]);
    assert_eq!(
        (index.records(), index.empty_records(), index.ngrams()),
        (3, 2, 1)
    );
}

#[test]
fn limit_counts_distinct_pairs() {
    let n = NonZeroUsize::new(2).unwrap();
    assert!(NgramIndex::build(n, ["a b a b a b"], 2).is_ok());
    let full = NgramIndex::build(n, ["a b c", "c d e"], 3).unwrap_err();
    assert_eq!((full.ngrams, full.limit), (4, 3));
}

/// Brute force: compare every window of document words with every window of
/// each record's words as strings, then merge spans per record.
fn model(n: usize, records: &[Vec<String>], doc: &[(String, usize, usize)]) -> Vec<Match> {
    let mut out = Vec::new();
    for (record, words) in records.iter().enumerate() {
        let windows: Vec<&[String]> = words.windows(n).collect();
        for (first, window) in doc.windows(n).enumerate() {
            let has_letter = window
                .iter()
                .any(|(w, ..)| w.chars().any(char::is_alphabetic));
            let same = |w: &&[String]| w.iter().zip(window).all(|(a, (b, ..))| a == b);
            if has_letter && windows.iter().any(same) {
                out.push(Match {
                    record: record as u32,
                    start: doc[first].1,
                    end: doc[first + n - 1].2,
                });
            }
        }
    }
    out.sort();
    let mut merged: Vec<Match> = Vec::new();
    for m in out {
        match merged.last_mut() {
            Some(last) if last.record == m.record && m.start <= last.end => {
                last.end = last.end.max(m.end);
            }
            _ => merged.push(m),
        }
    }
    merged
}

/// ASCII words from a tiny vocabulary, so windows repeat often.
fn word() -> impl Strategy<Value = String> {
    prop_oneof!["a", "b", "c", "7", "Ab"].prop_map(String::from)
}

fn separator() -> impl Strategy<Value = &'static str> {
    prop_oneof![Just(" "), Just(", "), Just("\n"), Just(" - "), Just("!")]
}

proptest! {
    #[test]
    fn matches_brute_force(
        n in 1_usize..5,
        records in prop::collection::vec(prop::collection::vec(word(), 0..8), 0..4),
        doc in prop::collection::vec((word(), separator()), 0..24),
    ) {
        let records: Vec<Vec<String>> = records
            .into_iter()
            .map(|r| r.into_iter().map(|w| w.to_lowercase()).collect())
            .collect();
        let texts: Vec<String> = records.iter().map(|r| r.join(" ")).collect();
        let mut text = String::new();
        let mut words = Vec::new();
        for (word, separator) in doc {
            let start = text.len();
            text.push_str(&word);
            words.push((word.to_lowercase(), start, text.len()));
            text.push_str(separator);
        }
        let index = NgramIndex::build(
            NonZeroUsize::new(n).unwrap(),
            texts.iter().map(String::as_str),
            1 << 20,
        ).unwrap();
        let mut actual = Vec::new();
        index.find(&text, &mut Words::default(), &mut actual);
        prop_assert_eq!(actual, model(n, &records, &words), "text {:?}", text);
    }
}
