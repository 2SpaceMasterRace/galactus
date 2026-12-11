//! Find evaluation benchmark text in a run and drop or tag the documents
//! that contain it (R5).
//!
//! Each benchmark record becomes one text, question then correct answer, so
//! n-grams that run from question into answer count while n-grams never
//! cross records. The benchmark files are pinned by SHA-256; fetch them with
//! `scripts/fetch-benchmarks`.

use std::fmt;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder, UInt32Builder, UInt64Builder};
use arrow_array::cast::AsArray;
use arrow_array::types::Int64Type;
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use galactus_kernels::{IndexFull, Match, NgramIndex, Words};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, Sidecar, document_text};
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "decontaminate";
const MATCHES: &str = "matches.parquet";
const REASON: &str = "contaminated";
/// Matches kept in `stats.json` with their text, first in input order.
const EXAMPLES: usize = 5;
/// Longest matched text kept per example, in bytes (cut at a character).
const EXAMPLE_BYTES: usize = 240;

/// An evaluation benchmark Galactus knows how to read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Benchmark {
    /// MMLU (`cais/mmlu`, config `all`): dev, validation and test.
    Mmlu,
    /// GSM8K (`openai/gsm8k`, config `main`): test.
    Gsm8k,
    /// HellaSwag (`Rowan/hellaswag`): validation.
    Hellaswag,
}

impl Benchmark {
    /// Every supported benchmark, in report order.
    pub const ALL: [Self; 3] = [Self::Mmlu, Self::Gsm8k, Self::Hellaswag];

    /// The name used in paths and output rows.
    pub fn id(self) -> &'static str {
        match self {
            Self::Mmlu => "mmlu",
            Self::Gsm8k => "gsm8k",
            Self::Hellaswag => "hellaswag",
        }
    }

    /// Splits read, with the SHA-256 of each pinned Parquet file.
    fn splits(self) -> &'static [(&'static str, &'static str)] {
        match self {
            // cais/mmlu @ c30699e8356da336a370243923dbaf21066bb9fe
            Self::Mmlu => &[
                (
                    "dev",
                    "2b19bde1ed8ca6b482fb283abc90e8e0d9d228947029c0b91795d64b28b3bc3f",
                ),
                (
                    "validation",
                    "66cdf0b090ccb657d18d13cd81e31fdc55c3467da9642ffb178653268a97c8ef",
                ),
                (
                    "test",
                    "74a41822ce7d3def56e1682f958469c04642a5336a5ce912fa375fdb90fb25d7",
                ),
            ],
            // openai/gsm8k @ 740312add88f781978c0658806c59bc2815b9866
            Self::Gsm8k => &[(
                "test",
                "ee7b8da9e381df27b9e3f7758a159ab2bdaa4dbaa910546cbbc47e0cb44e4f59",
            )],
            // Rowan/hellaswag @ 218ec52e09a7e7462a5400043bb9a69a41d06b76
            Self::Hellaswag => &[(
                "validation",
                "899813071e1e95efafec90f856e1987d2150fa4d020fc005df6962c259f660cd",
            )],
        }
    }

    /// Question and correct answer of every row of one split's batch.
    fn texts(self, batch: &RecordBatch, out: &mut Vec<String>) -> Result<()> {
        let column = |name: &str| {
            batch
                .column_by_name(name)
                .with_context(|| format!("missing column {name:?}"))
        };
        let text = |name: &str| -> Result<&StringArray> {
            column(name)?
                .as_string_opt::<i32>()
                .with_context(|| format!("expected UTF-8 column {name:?}"))
        };
        let choice = |name: &str, row: usize, index: usize| -> Result<String> {
            let lists = column(name)?
                .as_list_opt::<i32>()
                .with_context(|| format!("expected list column {name:?}"))?;
            let choices = lists.value(row);
            let choices = choices
                .as_string_opt::<i32>()
                .with_context(|| format!("expected UTF-8 items in {name:?}"))?;
            ensure!(
                index < choices.len(),
                "row {row}: answer {index} out of {} choices",
                choices.len()
            );
            Ok(choices.value(index).to_owned())
        };
        for row in 0..batch.num_rows() {
            let (question, answer) = match self {
                Self::Mmlu => {
                    let answer = column("answer")?
                        .as_primitive_opt::<Int64Type>()
                        .context("expected int64 column \"answer\"")?
                        .value(row);
                    let index = usize::try_from(answer)
                        .with_context(|| format!("row {row}: negative answer {answer}"))?;
                    (text("question")?.value(row), choice("choices", row, index)?)
                }
                Self::Gsm8k => (
                    text("question")?.value(row),
                    text("answer")?.value(row).to_owned(),
                ),
                Self::Hellaswag => {
                    let label = text("label")?.value(row);
                    let index = label
                        .parse()
                        .with_context(|| format!("row {row}: label {label:?} is not an index"))?;
                    (text("ctx")?.value(row), choice("endings", row, index)?)
                }
            };
            out.push(format!("{question} {answer}"));
        }
        Ok(())
    }
}

impl fmt::Display for Benchmark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Configuration for a decontamination run.
#[derive(Clone, Debug, Serialize)]
pub struct DecontaminateOptions {
    /// Benchmarks to match against, in report order.
    pub benchmarks: Vec<Benchmark>,
    /// Directory holding `<benchmark>/<split>.parquet`.
    pub benchmark_dir: PathBuf,
    /// Words per n-gram.
    pub ngram: NonZeroUsize,
    /// Tag contaminated documents but keep them.
    pub keep_contaminated: bool,
    /// Most (n-gram, record) pairs the index may hold, about 24 bytes each.
    pub max_ngrams: NonZeroUsize,
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
}

impl DecontaminateOptions {
    /// Where `scripts/fetch-benchmarks` puts the benchmark files.
    pub const DEFAULT_BENCHMARK_DIR: &str = "data/demo/r5";
}

impl Default for DecontaminateOptions {
    fn default() -> Self {
        Self {
            benchmarks: Benchmark::ALL.to_vec(),
            benchmark_dir: PathBuf::from(Self::DEFAULT_BENCHMARK_DIR),
            // GPT-3's n. On raw Common Crawl, n = 8 also matched generic
            // phrases ("which of the following is an example of") in 2,162
            // documents; n = 13 matched 15, all quotations of benchmark text.
            ngram: NonZeroUsize::new(13).unwrap(),
            keep_contaminated: false,
            // About 480 MB resident; the three default benchmarks need about 1.3 million.
            max_ngrams: NonZeroUsize::new(20_000_000).unwrap(),
            batch_rows: NonZeroUsize::new(256).unwrap(),
        }
    }
}

/// Counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct DecontaminateProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows written.
    pub rows_kept: u64,
    /// Rows removed.
    pub rows_dropped: u64,
    /// Rows containing benchmark text, kept or not.
    pub rows_contaminated: u64,
    /// Rows written to `matches.parquet`.
    pub matches: u64,
}

impl Rows for DecontaminateProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// What one benchmark split matched.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SplitCounts {
    /// Benchmark ID.
    pub benchmark: String,
    /// Split name.
    pub split: String,
    /// Records read.
    pub records: u64,
    /// Records with no n-gram containing a letter, which can never match.
    pub empty_records: u64,
    /// Records found in at least one document.
    pub records_matched: u64,
    /// Documents containing at least one of its records.
    pub documents: u64,
}

/// One match with its document text, for display.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MatchExample {
    /// Document containing the text.
    pub doc_id: String,
    /// Benchmark ID.
    pub benchmark: String,
    /// Split name.
    pub split: String,
    /// Row of the record in its split file.
    pub record: u32,
    /// First byte of the span in the document text.
    pub start: u64,
    /// One past the last byte of the span.
    pub end: u64,
    /// The span's text, cut to at most 240 bytes.
    pub text: String,
}

/// Counts, output sizes and time for a completed decontamination run.
#[derive(Debug, Deserialize, Serialize)]
pub struct DecontaminateStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: DecontaminateProgress,
    /// Words per n-gram.
    pub ngram: usize,
    /// Distinct (n-gram, record) pairs indexed.
    pub index_ngrams: u64,
    /// Per benchmark split, in option order.
    pub splits: Vec<SplitCounts>,
    /// The first few matches in input order.
    pub examples: Vec<MatchExample>,
    /// Bytes in the output documents file.
    pub documents_bytes: u64,
    /// Bytes in the output decisions file.
    pub decisions_bytes: u64,
    /// Bytes in the output matches file.
    pub matches_bytes: u64,
    /// Time through syncing every Parquet file.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

/// Why a decontamination run could not complete.
#[derive(Debug)]
pub enum DecontaminateError {
    /// The input run, a document, or an option needs correction.
    Input(anyhow::Error),
    /// A benchmark file is missing, unpinned or unreadable; run
    /// `scripts/fetch-benchmarks`.
    Benchmarks(anyhow::Error),
    /// The benchmarks need a larger `max_ngrams`.
    IndexFull(IndexFull),
    /// The stage could not read, write or publish a fresh run.
    Run(anyhow::Error),
}

impl fmt::Display for DecontaminateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("invalid or unreadable decontamination input"),
            Self::Benchmarks(_) => {
                f.write_str("benchmark files unusable; fetch them with scripts/fetch-benchmarks")
            }
            Self::IndexFull(full) => write!(f, "{full}; raise --max-ngrams"),
            Self::Run(_) => f.write_str("decontamination run failed"),
        }
    }
}

impl std::error::Error for DecontaminateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) | Self::Benchmarks(error) | Self::Run(error) => Some(error.as_ref()),
            Self::IndexFull(full) => Some(full),
        }
    }
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    documents: &'static str,
    decisions: &'static str,
    matches: &'static str,
    rows: u64,
    options: &'a DecontaminateOptions,
    benchmark_files: Vec<BenchmarkFile>,
}

#[derive(Serialize)]
struct BenchmarkFile {
    benchmark: Benchmark,
    split: &'static str,
    sha256: &'static str,
}

/// The records of every selected split, indexed.
struct Benchmarks {
    index: NgramIndex,
    /// `(benchmark, split)` for each entry of `first_record`.
    splits: Vec<(Benchmark, &'static str)>,
    /// Index record number of each split's first row, plus the total.
    first_record: Vec<u32>,
}

impl Benchmarks {
    fn load(options: &DecontaminateOptions) -> Result<Self, DecontaminateError> {
        let mut texts = Vec::new();
        let mut splits = Vec::new();
        let mut first_record = vec![0];
        for &benchmark in &options.benchmarks {
            for &(split, sha256) in benchmark.splits() {
                let path = options
                    .benchmark_dir
                    .join(benchmark.id())
                    .join(format!("{split}.parquet"));
                read_split(benchmark, &path, sha256, &mut texts)
                    .with_context(|| format!("read {benchmark} {split} from {}", path.display()))
                    .map_err(DecontaminateError::Benchmarks)?;
                splits.push((benchmark, split));
                first_record.push(
                    u32::try_from(texts.len())
                        .context("more than u32::MAX benchmark records")
                        .map_err(DecontaminateError::Benchmarks)?,
                );
            }
        }
        let index = NgramIndex::build(
            options.ngram,
            texts.iter().map(String::as_str),
            options.max_ngrams.get(),
        )
        .map_err(DecontaminateError::IndexFull)?;
        Ok(Self {
            index,
            splits,
            first_record,
        })
    }

    /// The split holding index record `record`, and the record's row in it.
    fn locate(&self, record: u32) -> (usize, u32) {
        let split = self.first_record.partition_point(|&first| first <= record) - 1;
        (split, record - self.first_record[split])
    }
}

fn read_split(
    benchmark: Benchmark,
    path: &Path,
    sha256: &str,
    texts: &mut Vec<String>,
) -> Result<()> {
    let actual = crate::cache::sha256_file(path)?;
    ensure!(
        actual == sha256,
        "SHA-256 {actual} does not match the pinned {sha256}"
    );
    let file = std::fs::File::open(path)?;
    for batch in ParquetRecordBatchReaderBuilder::try_new(file)?.build()? {
        benchmark.texts(&batch?, texts)?;
    }
    Ok(())
}

/// Drop (or, with `keep_contaminated`, tag) every document sharing a word
/// n-gram with a selected benchmark record, and write each match's byte span
/// to `matches.parquet`.
///
/// Documents are matched in parallel within each batch; output order and
/// content do not depend on the thread count.
///
/// # Errors
///
/// [`DecontaminateError::Input`] for the input run, its rows or the options;
/// [`DecontaminateError::Benchmarks`] for missing or changed benchmark files;
/// [`DecontaminateError::IndexFull`] when `max_ngrams` is too small; and
/// [`DecontaminateError::Run`] for execution or publication. Retrying after
/// fixing the cause writes a fresh run; an incomplete directory has no
/// manifest.
pub fn decontaminate(
    input: &Path,
    destination: &Path,
    options: DecontaminateOptions,
    mut on_progress: impl FnMut(DecontaminateProgress),
) -> Result<(PathBuf, DecontaminateStats), DecontaminateError> {
    let start = Instant::now();
    if options.benchmarks.is_empty() {
        return Err(DecontaminateError::Input(anyhow::anyhow!(
            "select at least one benchmark"
        )));
    }
    if let Some(repeated) = options
        .benchmarks
        .iter()
        .enumerate()
        .find_map(|(i, b)| options.benchmarks[..i].contains(b).then_some(b))
    {
        return Err(DecontaminateError::Input(anyhow::anyhow!(
            "benchmark {repeated} was selected twice"
        )));
    }
    let input = DocumentRun::open(input).map_err(DecontaminateError::Input)?;
    // Served from the result cache when this input and options ran before.
    // The benchmark files are part of the semantics version: they are pinned.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| -> Result<String, DecontaminateError> {
            let documents = crate::cache::documents_fingerprint(&input.path)
                .map_err(DecontaminateError::Input)?;
            let benchmarks: Vec<&str> = options.benchmarks.iter().map(|b| b.id()).collect();
            Ok(crate::cache::fingerprint(&[
                "decontaminate",
                "1",
                &documents,
                &benchmarks.join(","),
                &options.ngram.to_string(),
                &options.keep_contaminated.to_string(),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<DecontaminateStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            STAGE,
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }

    let benchmarks = Benchmarks::load(&options)?;
    let (reader, schema) = input
        .reader(options.batch_rows, &["text", "doc_id"])
        .map_err(DecontaminateError::Input)?;
    let decision_schema = Arc::new(Schema::new(decision_fields([Field::new(
        "matched_records",
        DataType::UInt32,
        false,
    )])));
    let match_schema = Arc::new(Schema::new(vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("benchmark", DataType::Utf8, false),
        Field::new("split", DataType::Utf8, false),
        Field::new("record", DataType::UInt32, false),
        Field::new("start", DataType::UInt64, false),
        Field::new("end", DataType::UInt64, false),
    ]));
    let mut rows = DecontaminateProgress {
        rows_total: input.rows,
        ..DecontaminateProgress::default()
    };
    let splits = benchmarks.splits.len();
    let mut matched = vec![false; benchmarks.index.records()];
    let mut split_documents = vec![0_u64; splits];
    let mut doc_splits = vec![false; splits];
    let mut examples = Vec::new();
    let index = &benchmarks.index;
    let written = FilterStage {
        name: STAGE,
        destination,
        start,
        documents: schema,
        decisions: decision_schema.clone(),
    }
    .run_with_sidecar(
        Some(Sidecar {
            name: MATCHES,
            schema: match_schema.clone(),
        }),
        reader,
        &mut rows,
        |batch, rows| {
            let ids = strings(&batch, "doc_id")?;
            let text = strings(&batch, "text")?;
            let first_row = rows.rows_read;
            let found: Vec<Vec<Match>> = (0..batch.num_rows())
                .into_par_iter()
                .map_init(Words::default, |words, row| {
                    let value = document_text(text, ids, row, first_row + row as u64)?;
                    let mut out = Vec::new();
                    index.find(value, words, &mut out);
                    Ok(out)
                })
                .collect::<Result<_>>()
                .map_err(DecontaminateError::Input)?;

            let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
            let mut reasons = StringBuilder::new();
            let mut counts = UInt32Builder::with_capacity(batch.num_rows());
            let mut match_ids = StringBuilder::new();
            let mut match_benchmarks = StringBuilder::new();
            let mut match_splits = StringBuilder::new();
            let mut match_records = UInt32Builder::new();
            let mut match_starts = UInt64Builder::new();
            let mut match_ends = UInt64Builder::new();
            for (row, matches) in found.iter().enumerate() {
                let contaminated = !matches.is_empty();
                keep.append_value(!contaminated || options.keep_contaminated);
                reasons.append_option(contaminated.then_some(REASON));
                let mut records = 0_u32;
                doc_splits.fill(false);
                for (i, m) in matches.iter().enumerate() {
                    if i == 0 || matches[i - 1].record != m.record {
                        records += 1;
                    }
                    matched[m.record as usize] = true;
                    let (split, record) = benchmarks.locate(m.record);
                    doc_splits[split] = true;
                    let (benchmark, name) = benchmarks.splits[split];
                    match_ids.append_value(ids.value(row));
                    match_benchmarks.append_value(benchmark.id());
                    match_splits.append_value(name);
                    match_records.append_value(record);
                    match_starts.append_value(m.start as u64);
                    match_ends.append_value(m.end as u64);
                    if examples.len() < EXAMPLES {
                        let value = text.value(row);
                        let mut cut = m.end.min(m.start + EXAMPLE_BYTES);
                        while !value.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        examples.push(MatchExample {
                            doc_id: ids.value(row).to_owned(),
                            benchmark: benchmark.id().to_owned(),
                            split: name.to_owned(),
                            record,
                            start: m.start as u64,
                            end: m.end as u64,
                            text: value[m.start..cut].to_owned(),
                        });
                    }
                }
                for (count, &hit) in split_documents.iter_mut().zip(&doc_splits) {
                    *count += u64::from(hit);
                }
                counts.append_value(records);
                rows.rows_contaminated += u64::from(contaminated);
                rows.matches += matches.len() as u64;
            }
            let keep = keep.finish();
            rows.rows_read += batch.num_rows() as u64;
            rows.rows_kept += keep.true_count() as u64;
            rows.rows_dropped = rows.rows_read - rows.rows_kept;
            let decisions = RecordBatch::try_new(
                decision_schema.clone(),
                vec![
                    batch
                        .column_by_name("doc_id")
                        .context("missing doc_id column")?
                        .clone(),
                    Arc::new(keep.clone()),
                    Arc::new(reasons.finish()),
                    Arc::new(StringArray::new_null(batch.num_rows())),
                    Arc::new(counts.finish()),
                ],
            )?;
            let side = RecordBatch::try_new(
                match_schema.clone(),
                vec![
                    Arc::new(match_ids.finish()),
                    Arc::new(match_benchmarks.finish()),
                    Arc::new(match_splits.finish()),
                    Arc::new(match_records.finish()),
                    Arc::new(match_starts.finish()),
                    Arc::new(match_ends.finish()),
                ],
            )?;
            Ok((
                Classified {
                    documents: batch,
                    keep,
                    decisions,
                },
                (side.num_rows() > 0).then_some(side),
            ))
        },
        &mut on_progress,
    )
    .map_err(|error| {
        error
            .downcast::<DecontaminateError>()
            .unwrap_or_else(DecontaminateError::Run)
    })?;

    let split_counts = benchmarks
        .splits
        .iter()
        .enumerate()
        .map(|(split, &(benchmark, name))| {
            let records = benchmarks.first_record[split]..benchmarks.first_record[split + 1];
            SplitCounts {
                benchmark: benchmark.id().to_owned(),
                split: name.to_owned(),
                records: records.len() as u64,
                empty_records: records
                    .clone()
                    .filter(|&r| index.record_is_empty(r))
                    .count() as u64,
                records_matched: records.filter(|&r| matched[r as usize]).count() as u64,
                documents: split_documents[split],
            }
        })
        .collect();
    let stats = DecontaminateStats {
        rows,
        ngram: options.ngram.get(),
        index_ngrams: index.ngrams() as u64,
        splits: split_counts,
        examples,
        documents_bytes: written.documents_bytes,
        decisions_bytes: written.decisions_bytes,
        matches_bytes: written.sidecar_bytes,
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    let path = written.output.path().to_owned();
    written
        .output
        .publish(
            &stats,
            &Manifest {
                schema_version: 1,
                operation: STAGE,
                input: &input.path,
                documents: DOCUMENTS,
                decisions: DECISIONS,
                matches: MATCHES,
                rows: rows.rows_kept,
                options: &options,
                benchmark_files: options
                    .benchmarks
                    .iter()
                    .flat_map(|&benchmark| {
                        benchmark
                            .splits()
                            .iter()
                            .map(move |&(split, sha256)| BenchmarkFile {
                                benchmark,
                                split,
                                sha256,
                            })
                    })
                    .collect(),
            },
        )
        .map_err(DecontaminateError::Run)?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, STAGE, &path);
        crate::cache::record(
            root,
            STAGE,
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}
