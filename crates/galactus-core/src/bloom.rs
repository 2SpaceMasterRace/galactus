use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder, UInt64Builder};
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use galactus_kernels::BloomFilter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde::Serialize;
use xxhash_rust::xxh3::xxh3_128;

use crate::document_run::{DocumentRun, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::ingest::MAX_BATCH_ROWS;
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "dedup";

/// The key tested against the Bloom filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BloomScope {
    /// The complete text of each document.
    Document,
    /// The raw URL. Rows with a null or empty URL are kept and add no key.
    Url,
    /// Each nonblank line, the paragraph unit of extracted web text. Repeats are cut.
    Paragraph,
}

impl fmt::Display for BloomScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Document => "document",
            Self::Url => "url",
            Self::Paragraph => "paragraph",
        })
    }
}

impl FromStr for BloomScope {
    type Err = &'static str;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "document" => Ok(Self::Document),
            "url" => Ok(Self::Url),
            "paragraph" => Ok(Self::Paragraph),
            _ => Err("expected document, url, or paragraph"),
        }
    }
}

/// Batch size, scope and memory for a Bloom dedup run.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct BloomOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// What counts as one key.
    pub scope: BloomScope,
    /// Bit-array size. About 11 bits per distinct key gives a 1% false-positive rate.
    pub filter_bytes: NonZeroUsize,
    /// Also keep an exact set of key hashes and count the filter's false positives.
    ///
    /// The set costs memory in proportion to distinct keys, which is the cost
    /// the filter exists to avoid. Use it to size the filter, not in production.
    pub audit: bool,
}

impl Default for BloomOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
            scope: BloomScope::Document,
            filter_bytes: NonZeroUsize::new(64 << 20).unwrap(),
            audit: false,
        }
    }
}

/// Document and key counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct BloomProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows written, including edited rows.
    pub rows_kept: u64,
    /// Rows removed from the output.
    pub rows_dropped: u64,
    /// Kept rows whose text had paragraphs cut.
    pub rows_edited: u64,
    /// Keys tested against the filter.
    pub keys_checked: u64,
    /// Keys the filter reported as already seen: dropped rows or cut paragraphs.
    pub keys_repeated: u64,
}

impl Rows for BloomProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// What the exact audit set found.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct BloomAudit {
    /// Distinct keys, by 128-bit hash.
    pub distinct_keys: u64,
    /// New keys the filter reported as seen.
    pub false_positives: u64,
    /// `false_positives / distinct_keys`.
    pub measured_false_positive_rate: f64,
}

/// Result and filter state for a completed Bloom dedup run.
#[derive(Debug, Serialize)]
pub struct BloomStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: BloomProgress,
    /// Key scope used by this run.
    pub scope: BloomScope,
    /// Allocated bit-array bytes.
    pub filter_bytes: usize,
    /// Filter bits per key the filter reported as new.
    pub bits_per_key: f64,
    /// Fraction of filter bits set at the end of the run.
    pub occupancy: f64,
    /// Chance that a new key would report as seen, given the final bits.
    pub estimated_false_positive_rate: f64,
    /// Present when the run was audited.
    pub audit: Option<BloomAudit>,
    /// Bytes in the output documents file.
    pub documents_bytes: u64,
    /// Bytes in the output decisions file.
    pub decisions_bytes: u64,
    /// Time through syncing both Parquet files.
    pub elapsed_seconds: f64,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    documents: &'static str,
    decisions: &'static str,
    rows: u64,
    options: BloomOptions,
}

/// Drop or edit probable repeats, in input order, using a fixed-size Bloom filter.
///
/// Document and URL scopes drop whole rows. Paragraph scope cuts repeated
/// paragraphs from kept rows and drops a row only when every paragraph was a
/// repeat. Rows with no paragraphs are kept unchanged.
///
/// This is approximate: a false positive drops content that was new, and no
/// representative ID is recorded. Results depend on input order and are the
/// same on every run over the same input.
///
/// # Errors
///
/// Fails on invalid input or options, a filter that cannot be allocated, or
/// I/O. Failed runs do not publish a manifest.
pub fn bloom_dedup(
    input: &Path,
    destination: &Path,
    options: BloomOptions,
    mut on_progress: impl FnMut(BloomProgress),
) -> Result<(PathBuf, BloomStats)> {
    ensure!(
        options.batch_rows.get() <= MAX_BATCH_ROWS,
        "batch rows must be at most {MAX_BATCH_ROWS}"
    );
    let start = Instant::now();
    let mut keys = Keys {
        filter: BloomFilter::new(options.filter_bytes)?,
        audit: options.audit.then(Audit::default),
    };
    let input = DocumentRun::open(input)?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(input.documents()?)
        .with_context(|| format!("read Parquet metadata from {}", input.path.display()))?;
    let parquet_rows = u64::try_from(builder.metadata().file_metadata().num_rows())
        .context("negative Parquet row count")?;
    input.check_rows(parquet_rows)?;
    let schema = builder.schema().clone();
    let url = (options.scope == BloomScope::Url).then_some("url");
    for name in ["text", "doc_id"].into_iter().chain(url) {
        let index = schema
            .index_of(name)
            .with_context(|| format!("missing column {name:?}"))?;
        ensure!(
            schema.field(index).data_type() == &DataType::Utf8,
            "expected UTF-8 column {name:?}"
        );
    }
    let reader = builder
        .with_batch_size(options.batch_rows.get())
        .build()
        .context("build Bloom dedup reader")?;
    let decision_schema = Arc::new(Schema::new(vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("kept", DataType::Boolean, false),
        Field::new("reason", DataType::Utf8, true),
        Field::new("representative_doc_id", DataType::Utf8, true),
        Field::new("paragraphs_removed", DataType::UInt64, false),
    ]));
    let mut rows = BloomProgress {
        rows_total: input.rows,
        ..BloomProgress::default()
    };
    let stage = FilterStage {
        name: STAGE,
        destination,
        start,
        documents: schema,
        decisions: decision_schema.clone(),
    };
    let written = stage.run(
        reader,
        &mut rows,
        |batch, rows| classify(batch, options.scope, &mut keys, rows, &decision_schema),
        &mut on_progress,
    )?;
    let new_keys = rows.keys_checked - rows.keys_repeated;
    let stats = BloomStats {
        rows,
        scope: options.scope,
        filter_bytes: keys.filter.bytes(),
        bits_per_key: keys.filter.bytes() as f64 * 8.0 / new_keys.max(1) as f64,
        occupancy: keys.filter.occupancy(),
        estimated_false_positive_rate: keys.filter.estimated_false_positive_rate(),
        audit: keys.audit.map(|audit| {
            let distinct_keys = audit.seen.len() as u64;
            BloomAudit {
                distinct_keys,
                false_positives: audit.false_positives,
                measured_false_positive_rate: audit.false_positives as f64
                    / distinct_keys.max(1) as f64,
            }
        }),
        documents_bytes: written.documents_bytes,
        decisions_bytes: written.decisions_bytes,
        elapsed_seconds: start.elapsed().as_secs_f64(),
    };
    let path = written.output.path().to_owned();
    written.output.publish(
        &stats,
        &Manifest {
            schema_version: 1,
            operation: "bloom",
            input: &input.path,
            documents: DOCUMENTS,
            decisions: DECISIONS,
            rows: rows.rows_kept,
            options,
        },
    )?;
    Ok((path, stats))
}

/// The filter plus, when auditing, the exact set it is compared against.
struct Keys {
    filter: BloomFilter,
    audit: Option<Audit>,
}

#[derive(Default)]
struct Audit {
    seen: HashSet<u128>,
    false_positives: u64,
}

impl Keys {
    /// Whether the filter has probably seen `key`; records it either way.
    fn repeated(&mut self, key: &[u8], rows: &mut BloomProgress) -> Result<bool> {
        let repeated = self.filter.check_and_insert(key);
        rows.keys_checked += 1;
        rows.keys_repeated += u64::from(repeated);
        if let Some(audit) = &mut self.audit {
            let new = audit.seen.insert(xxh3_128(key));
            ensure!(
                repeated || new,
                "Bloom filter reported a repeated key as new"
            );
            audit.false_positives += u64::from(repeated && new);
        }
        Ok(repeated)
    }
}

enum Decision {
    Keep,
    Drop { paragraphs: u64 },
    Edit { text: String, paragraphs: u64 },
}

fn classify(
    batch: RecordBatch,
    scope: BloomScope,
    keys: &mut Keys,
    rows: &mut BloomProgress,
    decision_schema: &Arc<Schema>,
) -> Result<Classified> {
    let first_row = rows.rows_read;
    let ids = strings(&batch, "doc_id")?;
    let text = strings(&batch, "text")?;
    let urls = match scope {
        BloomScope::Url => Some(strings(&batch, "url")?),
        BloomScope::Document | BloomScope::Paragraph => None,
    };
    let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
    let mut reasons = StringBuilder::new();
    let mut removed = UInt64Builder::with_capacity(batch.num_rows());
    let mut edits = Vec::new();
    let mut spans = Vec::new();
    for row in 0..batch.num_rows() {
        let position = first_row + row as u64;
        let value = document_text(text, ids, row, position)?;
        let mut repeated = |key: &[u8]| keys.repeated(key, rows);
        let decision = match (scope, urls) {
            (BloomScope::Url, Some(urls)) if urls.is_null(row) || urls.value(row).is_empty() => {
                Decision::Keep
            }
            (BloomScope::Url, Some(urls)) => whole(repeated(urls.value(row).as_bytes())?),
            (BloomScope::Document, _) => whole(repeated(value.as_bytes())?),
            (BloomScope::Paragraph, _) => cut_paragraphs(value, &mut spans, repeated)?,
            (BloomScope::Url, None) => unreachable!("URL scope reads the url column"),
        };
        let (kept, reason, paragraphs) = match decision {
            Decision::Keep => (true, None, 0),
            Decision::Drop { paragraphs } => (false, Some("bloom_duplicate"), paragraphs),
            Decision::Edit { text, paragraphs } => {
                edits.push((row, text));
                (true, Some("bloom_paragraph_removed"), paragraphs)
            }
        };
        keep.append_value(kept);
        reasons.append_option(reason);
        removed.append_value(paragraphs);
    }
    let keep = keep.finish();
    rows.rows_read += batch.num_rows() as u64;
    rows.rows_kept += keep.true_count() as u64;
    rows.rows_dropped = rows.rows_read - rows.rows_kept;
    rows.rows_edited += edits.len() as u64;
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
            Arc::new(removed.finish()),
        ],
    )?;
    let documents = if edits.is_empty() {
        batch
    } else {
        let mut edits = edits.into_iter().peekable();
        let replaced = StringArray::from_iter((0..text.len()).map(|row| {
            Some(match edits.next_if(|(edited, _)| *edited == row) {
                Some((_, value)) => Cow::Owned(value),
                None => Cow::Borrowed(text.value(row)),
            })
        }));
        let mut columns = batch.columns().to_vec();
        columns[batch.schema().index_of("text")?] = Arc::new(replaced);
        RecordBatch::try_new(batch.schema(), columns)?
    };
    Ok(Classified {
        documents,
        keep,
        decisions,
    })
}

fn whole(repeated: bool) -> Decision {
    if repeated {
        Decision::Drop { paragraphs: 0 }
    } else {
        Decision::Keep
    }
}

/// Cut paragraphs that `repeated` reports as seen.
///
/// The text keeps its leading and trailing whitespace, and each kept paragraph
/// after the first keeps the separator that preceded it in the source. Every
/// output byte is a source byte, in source order, and no two kept paragraphs
/// run together. `spans` is reused scratch space.
fn cut_paragraphs(
    text: &str,
    spans: &mut Vec<(Range<usize>, bool)>,
    mut repeated: impl FnMut(&[u8]) -> Result<bool>,
) -> Result<Decision> {
    spans.clear();
    let mut cut = 0;
    for span in paragraphs(text) {
        let dropped = repeated(text[span.clone()].as_bytes())?;
        cut += u64::from(dropped);
        spans.push((span, dropped));
    }
    let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
        return Ok(Decision::Keep);
    };
    if cut == 0 {
        return Ok(Decision::Keep);
    }
    if cut == spans.len() as u64 {
        return Ok(Decision::Drop { paragraphs: cut });
    }
    let mut edited = String::with_capacity(text.len());
    edited.push_str(&text[..first.0.start]);
    let mut previous_end = None;
    let mut kept_any = false;
    for (span, dropped) in spans.iter() {
        if !dropped {
            if kept_any && let Some(end) = previous_end {
                edited.push_str(&text[end..span.start]);
            }
            edited.push_str(&text[span.clone()]);
            kept_any = true;
        }
        previous_end = Some(span.end);
    }
    edited.push_str(&text[last.0.end..]);
    Ok(Decision::Edit {
        text: edited,
        paragraphs: cut,
    })
}

/// Byte ranges of paragraphs: lines that are not all whitespace, without
/// their line ending. Extractors such as trafilatura, which produced FineWeb,
/// write one paragraph per line, and Dolma's paragraph dedup splits the same way.
fn paragraphs(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let start = offset;
        offset += line.len();
        let body = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        (!body.trim().is_empty()).then(|| start..start + body.len())
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::{Decision, cut_paragraphs};

    /// Cut paragraphs from `text` given the paragraphs already `seen`.
    fn check(seen: &[&str], text: &str, expected: Option<&str>) {
        let mut seen: HashSet<Vec<u8>> = seen.iter().map(|s| s.as_bytes().to_vec()).collect();
        let decision =
            cut_paragraphs(text, &mut Vec::new(), |key| Ok(!seen.insert(key.to_vec()))).unwrap();
        let actual = match decision {
            Decision::Keep => Some(text.to_owned()),
            Decision::Drop { .. } => None,
            Decision::Edit { text, .. } => Some(text),
        };
        assert_eq!(actual.as_deref(), expected, "input {text:?}");
    }

    #[test]
    fn cuts_keep_source_separators() {
        check(&[], "", Some(""));
        check(&[], "  \n\n ", Some("  \n\n "));
        check(&["a"], "a", None);
        check(&["a"], "a\n\na", None);
        check(&[], "a\n\na", Some("a"));
        check(&["b"], "a\n\nb\n\n\nc", Some("a\n\n\nc"));
        check(&["a"], "\na\n\nb\n", Some("\nb\n"));
        check(&["c"], "a\r\n\r\nb\r\n\r\nc\r\n", Some("a\r\n\r\nb\r\n"));
        check(&["x"], "a\n \t\nx\nb", Some("a\nb"));
        check(&["x", "y"], "w\n\nx\ny\n\nz", Some("w\n\nz"));
        check(
            &["Share this"],
            "Title\nBody\nShare this\nMore",
            Some("Title\nBody\nMore"),
        );
        check(&["a", "c"], "a\n\nb\n\nc\n\nd", Some("b\n\nd"));
    }

    /// A paragraph is one nonblank line.
    fn paragraph() -> impl Strategy<Value = String> {
        prop::sample::select(vec!["a", "b", "a b", " c", "a\t"]).prop_map(str::to_owned)
    }

    proptest! {
        /// Model: build each document from known paragraphs and separators,
        /// then rebuild the expected output from the first-seen paragraphs.
        #[test]
        fn matches_first_seen_model(
            docs in prop::collection::vec(
                (
                    prop::sample::select(vec!["", "\n", " \n"]),
                    prop::collection::vec(
                        (paragraph(), prop::sample::select(vec!["\n", "\n\n", "\n \n", "\r\n"])),
                        0..5,
                    ),
                    prop::sample::select(vec!["", "\n", "\n\n"]),
                ),
                0..8,
            ),
        ) {
            let mut seen = HashSet::new();
            let mut model_seen = HashSet::new();
            for (leading, parts, trailing) in docs {
                let mut text = leading.to_owned();
                for (index, (paragraph, _)) in parts.iter().enumerate() {
                    if index > 0 {
                        text.push_str(parts[index - 1].1);
                    }
                    text.push_str(paragraph);
                }
                text.push_str(trailing);

                let kept: Vec<usize> = (0..parts.len())
                    .filter(|&index| model_seen.insert(parts[index].0.clone()))
                    .collect();
                let expected = if parts.is_empty() || kept.len() == parts.len() {
                    Some(text.clone())
                } else if kept.is_empty() {
                    None
                } else {
                    let mut out = leading.to_owned();
                    for (position, &index) in kept.iter().enumerate() {
                        if position > 0 {
                            out.push_str(parts[index - 1].1);
                        }
                        out.push_str(&parts[index].0);
                    }
                    out.push_str(trailing);
                    Some(out)
                };
                let actual = match cut_paragraphs(&text, &mut Vec::new(), |key| {
                    Ok(!seen.insert(key.to_vec()))
                })
                .unwrap()
                {
                    Decision::Keep => Some(text.clone()),
                    Decision::Drop { .. } => None,
                    Decision::Edit { text, .. } => Some(text),
                };
                prop_assert_eq!(actual, expected, "input {:?}", text);
            }
        }
    }
}
