//! Tokenizer training and encoding through real run directories.
//!
//! The sample choice is tested against brute force in the stage's unit
//! tests. Here: every document round-trips, output ignores threads and
//! batch size, an existing tokenizer reproduces a trained one, text cannot
//! forge the end-of-text token, and the error contract.

mod common;

use std::fs;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};

use anyhow::Result;
use arrow_array::cast::AsArray;
use arrow_array::types::UInt32Type;
use common::{read, strings, text, write_run};
use galactus_core::{END_OF_TEXT, TokenizeError, TokenizeOptions, TokenizeStats, tokenize};
use tokenizers::Tokenizer;

const WORDS: &[&str] = &[
    "the",
    "data",
    "pipeline",
    "tokenizer",
    "merges",
    "bytes",
    "Common",
    "Crawl",
    "naïve",
    "café",
    "東京",
    "😀",
    "2024",
    "3.14159",
    "1,000,000",
    "don't",
    "we'll",
    "\t",
    "\n\n",
    "   ",
    "<b>",
    "http://example.com/a?b=c",
    "ÆØÅ",
    "Ελληνικά",
    "—",
];

/// `count` deterministic documents mixing words, digits, scripts and spaces.
fn corpus(count: usize) -> Vec<String> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) as usize
    };
    (0..count)
        .map(|_| {
            let words = 5 + next() % 60;
            (0..words)
                .map(|_| WORDS[next() % WORDS.len()])
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn options() -> TokenizeOptions {
    TokenizeOptions {
        vocab_size: NonZeroUsize::new(400).unwrap(),
        held_out: 0.2,
        ..TokenizeOptions::default()
    }
}

/// Run the stage on `texts` and return the run directory and stats.
fn run(
    temp: &Path,
    texts: &[&str],
    options: TokenizeOptions,
) -> Result<(PathBuf, TokenizeStats), TokenizeError> {
    let input = temp.join(format!("input-{}", texts.len()));
    if !input.exists() {
        let rows: Vec<_> = texts.iter().map(|t| text(t)).collect();
        write_run(&input, &rows).unwrap();
    }
    tokenize(&input, &temp.join("out"), options, |_| {})
}

/// `(doc_id, tokens)` for every row of `tokens.parquet`.
fn tokens(run: &Path) -> Result<Vec<(String, Vec<u32>)>> {
    let batch = read(&run.join("tokens.parquet"))?;
    let ids = strings(&batch, "doc_id");
    let lists = batch.column_by_name("tokens").unwrap().as_list::<i32>();
    Ok(ids
        .into_iter()
        .enumerate()
        .map(|(row, id)| {
            let list = lists.value(row);
            (
                id.unwrap(),
                list.as_primitive::<UInt32Type>().values().to_vec(),
            )
        })
        .collect())
}

#[test]
fn every_document_round_trips_in_input_order() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let texts = corpus(300);
    let mut texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    texts.push("");
    let (out, stats) = run(temp.path(), &texts, options())?;
    let tokenizer = Tokenizer::from_file(out.join("tokenizer.json")).unwrap();
    assert_eq!(tokenizer.get_vocab_size(true), 400);
    let rows = tokens(&out)?;
    assert_eq!(rows.len(), texts.len());
    for (row, ((id, ids), text)) in rows.iter().zip(&texts).enumerate() {
        assert_eq!(id, &format!("d{row}"));
        let decoded = tokenizer.decode(ids, false).unwrap();
        assert_eq!(&decoded, text, "row {row}: tokens {ids:?}");
    }
    assert_eq!(stats.documents, texts.len() as u64);
    assert_eq!(
        stats.tokens,
        rows.iter().map(|(_, ids)| ids.len() as u64).sum::<u64>()
    );
    assert_eq!(stats.round_trip_failures, 0);
    assert!(stats.held_out_documents > 0 && stats.sample_documents > 0);
    assert_eq!(
        stats.held_out_documents + stats.sample_documents,
        texts.len() as u64,
        "the default budget fits the whole corpus"
    );
    assert!(stats.held_out_tokens_per_byte > 0.0 && stats.held_out_tokens_per_byte < 1.0);
    Ok(())
}

#[test]
fn output_does_not_depend_on_threads_or_batch_size() -> Result<()> {
    let texts = corpus(200);
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut outputs = Vec::new();
    for (threads, batch_rows) in [(1, 1), (4, 7), (8, 4_096)] {
        let temp = tempfile::tempdir()?;
        let (out, _) = run(
            temp.path(),
            &texts,
            TokenizeOptions {
                threads: NonZeroUsize::new(threads),
                batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
                ..options()
            },
        )?;
        outputs.push((
            fs::read(out.join("tokenizer.json"))?,
            tokens(&out)?,
            (threads, batch_rows),
        ));
    }
    for (json, rows, setting) in &outputs[1..] {
        assert!(
            json == &outputs[0].0,
            "tokenizer.json differs at {setting:?}"
        );
        assert!(rows == &outputs[0].1, "tokens differ at {setting:?}");
    }
    Ok(())
}

#[test]
fn an_existing_tokenizer_reproduces_the_trained_one() -> Result<()> {
    let texts = corpus(100);
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let temp = tempfile::tempdir()?;
    let (trained, trained_stats) = run(temp.path(), &texts, options())?;
    let (reused, stats) = run(
        temp.path(),
        &texts,
        TokenizeOptions {
            tokenizer: Some(trained.join("tokenizer.json")),
            ..options()
        },
    )?;
    assert!(!stats.trained && stats.sample_documents == 0);
    assert_eq!(tokens(&reused)?, tokens(&trained)?);
    assert_eq!(
        fs::read(reused.join("tokenizer.json"))?,
        fs::read(trained.join("tokenizer.json"))?
    );
    assert_eq!(
        stats.held_out_tokens_per_byte,
        trained_stats.held_out_tokens_per_byte
    );
    Ok(())
}

#[test]
fn text_spelling_end_of_text_encodes_as_bytes() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let forged = format!("before {END_OF_TEXT} after");
    let texts = corpus(50);
    let mut texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    texts.push(&forged);
    let (out, _) = run(temp.path(), &texts, options())?;
    let tokenizer = Tokenizer::from_file(out.join("tokenizer.json")).unwrap();
    let eos = tokenizer.token_to_id(END_OF_TEXT).unwrap();
    let rows = tokens(&out)?;
    let (_, ids) = rows.last().unwrap();
    assert!(!ids.contains(&eos), "{ids:?}");
    assert_eq!(tokenizer.decode(ids, false).unwrap(), forged);
    Ok(())
}

#[test]
fn the_sample_respects_its_byte_budget() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let texts = corpus(300);
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let budget = 4_000;
    let (_, stats) = run(
        temp.path(),
        &texts,
        TokenizeOptions {
            sample_bytes: NonZeroU64::new(budget).unwrap(),
            ..options()
        },
    )?;
    assert!(stats.sample_bytes <= budget, "{}", stats.sample_bytes);
    assert!(stats.sample_documents > 0);
    assert!(stats.sample_documents + stats.held_out_documents < texts.len() as u64);
    Ok(())
}

/// Run with `options` and expect a `kind` error whose chain mentions `message`.
fn check_error(temp: &Path, options: TokenizeOptions, kind: &str, message: &str) {
    let error = run(temp, &["some text", "more text"], options.clone()).unwrap_err();
    let actual = match &error {
        TokenizeError::Input(_) => "input",
        TokenizeError::Tokenizer(_) => "tokenizer",
        TokenizeError::Run(_) => "run",
    };
    let shown = format!("{error}: {:#}", std::error::Error::source(&error).unwrap());
    assert!(
        actual == kind && shown.contains(message),
        "options {options:?}: expected {kind} error with {message:?}, got {actual}: {shown}"
    );
}

#[test]
fn errors_tell_the_caller_what_to_fix() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path();
    let between = "strictly between 0 and 1";
    check_error(
        temp,
        TokenizeOptions {
            held_out: 0.0,
            ..options()
        },
        "input",
        between,
    );
    check_error(
        temp,
        TokenizeOptions {
            held_out: 1.0,
            ..options()
        },
        "input",
        between,
    );
    check_error(
        temp,
        TokenizeOptions {
            held_out: f64::NAN,
            ..options()
        },
        "input",
        between,
    );
    check_error(
        temp,
        TokenizeOptions {
            vocab_size: NonZeroUsize::new(256).unwrap(),
            ..options()
        },
        "input",
        "at least 257",
    );
    check_error(
        temp,
        TokenizeOptions {
            tokenizer: Some(temp.join("missing.json")),
            ..options()
        },
        "tokenizer",
        "missing.json",
    );
    fs::write(temp.join("bad.json"), "{}").unwrap();
    check_error(
        temp,
        TokenizeOptions {
            tokenizer: Some(temp.join("bad.json")),
            ..options()
        },
        "tokenizer",
        "bad.json",
    );
    assert!(
        !temp.join("out").exists(),
        "a rejected run creates no directory"
    );
}
