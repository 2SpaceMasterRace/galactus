//! Packing through real run directories: the output contract a trainer
//! reads, independence from threads, memory and batch size, the shuffle,
//! and the error contract. Packing rules themselves are tested against
//! reference packers in `galactus-kernels/tests/pack.rs`.

mod common;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use arrow_array::builder::{ListBuilder, UInt32Builder};
use arrow_array::cast::AsArray;
use arrow_array::types::{Int32Type, UInt32Type, UInt64Type};
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use arrow_schema::{DataType, Field};
use galactus_core::{PackError, PackOptions, PackStats, PackStrategy, pack};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::file::properties::WriterProperties;
use serde_json::json;

const EOS: u32 = 0;
const PAD: u32 = 1;

/// A word-level tokenizer with `<|endoftext|>` = 0 and `<pad>` = 1.
fn tokenizer_json() -> String {
    json!({
        "version": "1.0",
        "truncation": null,
        "padding": null,
        "added_tokens": [
            {"id": 0, "content": "<|endoftext|>", "single_word": false, "lstrip": false,
             "rstrip": false, "normalized": false, "special": true},
            {"id": 1, "content": "<pad>", "single_word": false, "lstrip": false,
             "rstrip": false, "normalized": false, "special": true}
        ],
        "normalizer": null,
        "pre_tokenizer": null,
        "post_processor": null,
        "decoder": null,
        "model": {"type": "WordLevel", "vocab": {"<|endoftext|>": 0, "<pad>": 1, "a": 2},
                  "unk_token": "a"}
    })
    .to_string()
}

/// Document `i` has `lens[i]` tokens `i * 1000 + 2 + position`, so every
/// token names its document and offset and none is EOS or padding.
fn documents(lens: &[u32]) -> Vec<Vec<u32>> {
    lens.iter()
        .enumerate()
        .map(|(doc, &len)| (0..len).map(|t| doc as u32 * 1000 + 2 + t).collect())
        .collect()
}

/// A completed `tokenize` run, two documents per row group.
fn write_tokens_run(dir: &Path, docs: &[Vec<u32>]) -> Result<()> {
    common::disable_cache();
    fs::create_dir(dir)?;
    let mut tokens = ListBuilder::new(UInt32Builder::new()).with_field(Field::new(
        "item",
        DataType::UInt32,
        false,
    ));
    for doc in docs {
        tokens.values().append_slice(doc);
        tokens.append(true);
    }
    let columns: [(&str, ArrayRef); 2] = [
        (
            "doc_id",
            Arc::new(StringArray::from_iter_values(
                (0..docs.len()).map(|row| format!("d{row}")),
            )),
        ),
        ("tokens", Arc::new(tokens.finish())),
    ];
    let batch = RecordBatch::try_from_iter(columns)?;
    let properties = WriterProperties::builder()
        .set_max_row_group_row_count(Some(2))
        .build();
    let mut writer = ArrowWriter::try_new(
        File::create(dir.join("tokens.parquet"))?,
        batch.schema(),
        Some(properties),
    )?;
    writer.write(&batch)?;
    writer.close()?;
    fs::write(dir.join("tokenizer.json"), tokenizer_json())?;
    let manifest = json!({
        "schema_version": 1, "operation": "tokenize", "tokenizer": "tokenizer.json",
        "tokens": "tokens.parquet", "rows": docs.len()
    });
    fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    Ok(())
}

fn options(l: u32) -> PackOptions {
    PackOptions {
        seq_len: NonZeroU32::new(l).unwrap(),
        open_sequences: NonZeroUsize::new(3).unwrap(),
        pad: "<pad>".to_owned(),
        ..PackOptions::default()
    }
}

/// One output row of `sequences.parquet`.
#[derive(Debug, PartialEq)]
struct Row {
    tokens: Vec<u32>,
    valid: u32,
    cu_seqlens: Vec<i32>,
    position_ids: Vec<i32>,
}

/// `spans.parquet` as (sequence_id, doc_id, doc_offset, seq_offset, length).
type SpanRow = (u64, String, u32, u32, u32);

fn read_output(run: &Path) -> Result<(Vec<Row>, Vec<SpanRow>)> {
    let mut rows = Vec::new();
    let reader =
        ParquetRecordBatchReaderBuilder::try_new(File::open(run.join("sequences.parquet"))?)?
            .build()?;
    for batch in reader {
        let batch = batch?;
        let ids = batch.column(0).as_primitive::<UInt64Type>();
        let tokens = batch.column(1).as_list::<i32>();
        let valid = batch.column(2).as_primitive::<UInt32Type>();
        let cu = batch.column(3).as_list::<i32>();
        let positions = batch.column(4).as_list::<i32>();
        for i in 0..batch.num_rows() {
            assert_eq!(
                ids.value(i),
                rows.len() as u64,
                "sequence_id is the row number"
            );
            rows.push(Row {
                tokens: tokens
                    .value(i)
                    .as_primitive::<UInt32Type>()
                    .values()
                    .to_vec(),
                valid: valid.value(i),
                cu_seqlens: cu.value(i).as_primitive::<Int32Type>().values().to_vec(),
                position_ids: positions
                    .value(i)
                    .as_primitive::<Int32Type>()
                    .values()
                    .to_vec(),
            });
        }
    }
    let mut spans = Vec::new();
    let reader = ParquetRecordBatchReaderBuilder::try_new(File::open(run.join("spans.parquet"))?)?
        .build()?;
    for batch in reader {
        let batch = batch?;
        let seq = batch.column(0).as_primitive::<UInt64Type>();
        let doc = batch.column(1).as_string::<i32>();
        let doc_offset = batch.column(2).as_primitive::<UInt32Type>();
        let seq_offset = batch.column(3).as_primitive::<UInt32Type>();
        let len = batch.column(4).as_primitive::<UInt32Type>();
        for i in 0..batch.num_rows() {
            spans.push((
                seq.value(i),
                doc.value(i).to_owned(),
                doc_offset.value(i),
                seq_offset.value(i),
                len.value(i),
            ));
        }
    }
    Ok((rows, spans))
}

fn run(
    temp: &Path,
    name: &str,
    docs: &[Vec<u32>],
    options: PackOptions,
) -> Result<(PathBuf, PackStats)> {
    let input = temp.join(format!("{name}-input"));
    write_tokens_run(&input, docs)?;
    Ok(pack(&input, &temp.join(name), options, |_| {})?)
}

/// What a trainer relies on, checked against the input documents.
fn check_contract(docs: &[Vec<u32>], l: u32, rows: &[Row], spans: &[SpanRow], stats: &PackStats) {
    let l = l as usize;
    let mut by_sequence: BTreeMap<u64, Vec<&SpanRow>> = BTreeMap::new();
    for span in spans {
        by_sequence.entry(span.0).or_default().push(span);
    }
    let mut rebuilt: BTreeMap<&str, Vec<(u32, Vec<u32>)>> = BTreeMap::new();
    for (s, row) in rows.iter().enumerate() {
        let n = row.valid as usize;
        assert_eq!(
            row.tokens.len(),
            l,
            "sequence {s}: tokens must be exactly L"
        );
        assert!((1..=l).contains(&n), "sequence {s}: {n} valid tokens");
        assert!(
            row.tokens[n..].iter().all(|&t| t == PAD),
            "sequence {s}: padding must fill the tail: {:?}",
            &row.tokens[n..]
        );
        assert!(
            row.position_ids[n..].iter().all(|&p| p == 0),
            "sequence {s}: pad positions"
        );
        let own = &by_sequence[&(s as u64)];
        let mut expected_cu: Vec<i32> = own.iter().map(|span| span.3 as i32).collect();
        expected_cu.push(n as i32);
        assert_eq!(row.cu_seqlens, expected_cu, "sequence {s}: cu_seqlens");
        let mut at = 0;
        for span in own {
            assert_eq!(span.3, at, "sequence {s}: spans must tile from 0");
            let range = span.3 as usize..(span.3 + span.4) as usize;
            let expected_positions: Vec<i32> = (0..span.4 as i32).collect();
            assert_eq!(
                row.position_ids[range.clone()],
                expected_positions,
                "sequence {s}: positions restart per span"
            );
            rebuilt
                .entry(span.1.as_str())
                .or_default()
                .push((span.2, row.tokens[range].to_vec()));
            at += span.4;
        }
        assert_eq!(
            at as usize, n,
            "sequence {s}: spans must cover the valid tokens"
        );
    }
    for (i, doc) in docs.iter().enumerate() {
        let id = format!("d{i}");
        let mut parts = rebuilt.remove(id.as_str()).unwrap_or_default();
        parts.sort_by_key(|p| p.0);
        let joined: Vec<u32> = parts.into_iter().flat_map(|p| p.1).collect();
        let mut expected = doc.clone();
        expected.push(EOS);
        assert_eq!(
            joined, expected,
            "{id} must reassemble exactly from its spans"
        );
    }
    assert!(
        rebuilt.is_empty(),
        "spans name unknown documents: {:?}",
        rebuilt.keys()
    );
    let valid: u64 = rows.iter().map(|r| u64::from(r.valid)).sum();
    assert_eq!(stats.valid_tokens, valid);
    assert_eq!(stats.sequences, rows.len() as u64);
    assert_eq!(stats.padding_tokens, (rows.len() * l) as u64 - valid);
}

/// Lengths with exact tiles, a document of L + 1 tokens, a multiple of L,
/// and empty documents.
const LENS: &[u32] = &[7, 0, 9, 3, 4, 16, 1, 6, 2, 0, 5, 7, 11, 3, 8, 2];

#[test]
fn every_strategy_meets_the_output_contract() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let docs = documents(LENS);
    for strategy in [
        PackStrategy::BestFit,
        PackStrategy::Bfd,
        PackStrategy::Ffd,
        PackStrategy::Chunk,
    ] {
        let name = format!("{strategy:?}");
        let (out, stats) = run(
            temp.path(),
            &name,
            &docs,
            PackOptions {
                strategy,
                ..options(8)
            },
        )?;
        let (rows, spans) = read_output(&out)?;
        check_contract(&docs, 8, &rows, &spans, &stats);
        assert!(out.join("manifest.json").exists() && out.join("tokenizer.json").exists());
        assert!(!out.join(".spill").exists(), "spill files must be removed");
    }
    Ok(())
}

#[test]
fn output_does_not_depend_on_threads_memory_or_batch_size() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lens: Vec<u32> = (0..300).map(|i| (i * 37 + 11) % 50).collect();
    let docs = documents(&lens);
    let base = options(16);
    let (reference, _) = run(temp.path(), "reference", &docs, base.clone())?;
    let expected = read_output(&reference)?;
    for (name, variant) in [
        (
            "one-thread",
            PackOptions {
                threads: NonZeroUsize::new(1),
                ..base.clone()
            },
        ),
        (
            "four-threads",
            PackOptions {
                threads: NonZeroUsize::new(4),
                ..base.clone()
            },
        ),
        // 64 bytes holds one sequence: many buckets.
        (
            "tiny-memory",
            PackOptions {
                memory_bytes: NonZeroU64::new(64).unwrap(),
                ..base.clone()
            },
        ),
        (
            "one-row-batches",
            PackOptions {
                batch_rows: NonZeroUsize::new(1).unwrap(),
                ..base.clone()
            },
        ),
    ] {
        let (out, stats) = run(temp.path(), name, &docs, variant)?;
        assert!(
            name != "tiny-memory" || stats.buckets > 1,
            "tiny memory must spill to several buckets"
        );
        for file in ["sequences.parquet", "spans.parquet"] {
            assert!(
                fs::read(out.join(file))? == fs::read(reference.join(file))?,
                "{name}: {file} differs byte for byte from the reference run"
            );
        }
        assert!(
            read_output(&out)? == expected,
            "{name}: output differs from the reference run"
        );
    }
    Ok(())
}

#[test]
fn the_seed_reorders_sequences_and_nothing_else() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lens: Vec<u32> = (0..200).map(|i| (i * 13 + 5) % 40).collect();
    let docs = documents(&lens);
    let (a, _) = run(temp.path(), "seed-0", &docs, options(16))?;
    let (b, _) = run(
        temp.path(),
        "seed-1",
        &docs,
        PackOptions {
            seed: 1,
            ..options(16)
        },
    )?;
    let ((rows_a, _), (rows_b, _)) = (read_output(&a)?, read_output(&b)?);
    assert_ne!(
        rows_a, rows_b,
        "a different seed must give a different order"
    );
    let mut sorted_a: Vec<_> = rows_a.iter().map(|r| r.tokens.clone()).collect();
    let mut sorted_b: Vec<_> = rows_b.iter().map(|r| r.tokens.clone()).collect();
    sorted_a.sort();
    sorted_b.sort();
    assert_eq!(sorted_a, sorted_b, "the seed must only reorder sequences");
    Ok(())
}

#[test]
fn errors_name_what_to_fix() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let docs = documents(&[3, 4]);
    let input = temp.path().join("input");
    write_tokens_run(&input, &docs)?;
    let check = |options: PackOptions, expected: &str| {
        let error = pack(&input, &temp.path().join("out"), options, |_| {}).unwrap_err();
        let message = match &error {
            PackError::Input(e) | PackError::Run(e) => format!("{e:#}"),
        };
        assert!(
            matches!(error, PackError::Input(_)) && message.contains(expected),
            "expected an input error containing {expected:?}, got {error:?}: {message}"
        );
    };
    check(
        PackOptions {
            eos: "<eos>".to_owned(),
            ..options(8)
        },
        "--eos \"<eos>\" is not in the vocabulary",
    );
    check(
        PackOptions {
            pad: "<none>".to_owned(),
            ..options(8)
        },
        "--pad \"<none>\" is not in the vocabulary",
    );
    check(
        PackOptions {
            memory_bytes: NonZeroU64::new(8).unwrap(),
            ..options(8)
        },
        "--memory-mib must hold at least one sequence",
    );
    // A run that is not a tokenize run.
    let documents_run = temp.path().join("documents");
    fs::create_dir(&documents_run)?;
    fs::write(
        documents_run.join("manifest.json"),
        r#"{"schema_version": 1, "operation": "ingest", "tokenizer": "", "tokens": "", "rows": 0}"#,
    )?;
    let error = pack(&documents_run, &temp.path().join("out"), options(8), |_| {}).unwrap_err();
    assert!(
        matches!(&error, PackError::Input(e) if format!("{e:#}").contains("pack reads the output of `galactus tokenize`")),
        "got {error:?}"
    );
    Ok(())
}
