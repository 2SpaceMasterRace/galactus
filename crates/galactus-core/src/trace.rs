//! Point lookups over a lineage run (R8): sequence → spans → documents →
//! decisions → source record, and document → sequences.
//!
//! Every lookup reads only what its key selects. `spans.parquet` is sorted
//! by `sequence_id` and `lineage.parquet` by `doc_id`, both with a page
//! index, so a lookup reads the footer, the page index, and the one page per
//! projected column whose min/max range holds the key. `lineage.parquet` also
//! has a bloom filter per row group, which skips row groups without reading
//! their pages. A document's text is one row of the tokenize input, read by
//! row number through that file's offset index. [`TraceIo`] counts the bytes
//! each lookup read.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use arrow_array::cast::AsArray;
use arrow_array::types::{UInt16Type, UInt32Type, UInt64Type};
use arrow_array::{Array, RecordBatch};
use bytes::Bytes;
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{
    ArrowReaderOptions, ParquetRecordBatchReaderBuilder, RowSelection, RowSelector,
};
use parquet::file::metadata::PageIndexPolicy;
use parquet::file::page_index::column_index::ColumnIndexMetaData;
use parquet::file::reader::{ChunkReader, Length};
use parquet::file::statistics::Statistics;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lineage::{LINEAGE, SPANS};
use crate::warc::{MemberReader, Record};

/// What to trace.
#[derive(Clone, Debug)]
pub enum TraceTarget {
    /// A packed sequence, by ID.
    Sequence(u64),
    /// A document, by `doc_id`.
    Document(String),
}

/// Options for [`trace`].
#[derive(Clone, Copy, Debug)]
pub struct TraceOptions {
    /// Read each document's source record and compare it with the text.
    pub source: bool,
    /// Bytes of text shown per span; 0 shows none.
    pub preview_bytes: usize,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self {
            source: false,
            preview_bytes: 120,
        }
    }
}

/// Why a trace could not be answered.
#[derive(Debug)]
pub enum TraceError {
    /// The directory is not a completed lineage run.
    NotLineage(anyhow::Error),
    /// No sequence or document has this key.
    NotFound(String),
    /// A source record is not what the lineage recorded: the source file
    /// changed or moved.
    SourceChanged(String),
    /// Reading failed.
    Io(anyhow::Error),
}

impl std::fmt::Display for TraceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotLineage(_) => f.write_str("not a completed lineage run"),
            Self::NotFound(key) => write!(f, "{key} is not in this lineage"),
            Self::SourceChanged(reason) => write!(f, "source record changed: {reason}"),
            Self::Io(_) => f.write_str("trace failed"),
        }
    }
}

impl std::error::Error for TraceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotLineage(error) | Self::Io(error) => Some(error.as_ref()),
            Self::NotFound(_) | Self::SourceChanged(_) => None,
        }
    }
}

/// Bytes and time one trace took.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct TraceIo {
    /// Bytes read from Parquet files, footers and page indexes included.
    pub parquet_bytes: u64,
    /// Bytes read from source files.
    pub source_bytes: u64,
    /// Read calls.
    pub reads: u64,
    /// Wall seconds, opening the run included.
    pub seconds: f64,
}

/// A trace's answer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trace {
    /// The sequence, when tracing one.
    pub sequence_id: Option<u64>,
    /// Spans of the sequence in order, or of the document in every sequence.
    pub spans: Vec<SpanTrace>,
    /// The documents involved, in first-span order.
    pub documents: Vec<DocumentTrace>,
    /// What the lookup cost.
    pub io: TraceIo,
}

/// One span.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpanTrace {
    /// The sequence.
    pub sequence_id: u64,
    /// Start in the sequence, in tokens.
    pub seq_offset: u32,
    /// Tokens.
    pub length: u32,
    /// The document.
    pub doc_id: String,
    /// Start in the document, in tokens.
    pub doc_offset: u32,
    /// UTF-8 byte range in the document text, half-open.
    pub byte_start: u64,
    /// End of the byte range.
    pub byte_end: u64,
    /// The span ends with the document's end-of-text token.
    pub eos: bool,
    /// The first bytes of the span's text, lossily decoded.
    pub preview: String,
}

/// One stage's decision.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecisionTrace {
    /// The stage.
    pub stage: String,
    /// Position of its run in the chain (1 = first after ingest).
    pub run: u16,
    /// Whether the document went on.
    pub kept: bool,
    /// The reason code, if any.
    pub reason: Option<String>,
    /// The document kept in its place, for a duplicate.
    pub representative_doc_id: Option<String>,
}

/// One document's lineage.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentTrace {
    /// The document.
    pub doc_id: String,
    /// The source file, as ingest recorded it.
    pub source_path: Option<String>,
    /// Record ordinal in the source file.
    pub source_row: u64,
    /// `WARC-Record-ID`, or the FineWeb `id`.
    pub record_id: Option<String>,
    /// URL.
    pub url: Option<String>,
    /// Compressed offset of the record's gzip member.
    pub record_offset: Option<u64>,
    /// Compressed length of the member.
    pub record_length: Option<u64>,
    /// Bytes of text as tokenized.
    pub text_bytes: Option<u64>,
    /// The text is the source record's block byte for byte.
    pub text_exact: Option<bool>,
    /// `packed` or `dropped`.
    pub end_state: String,
    /// The stage that dropped it.
    pub end_stage: Option<String>,
    /// Every stage's decision, in chain order.
    pub decisions: Vec<DecisionTrace>,
    /// Row in the tokenize input.
    pub input_row: Option<u64>,
    /// Tokens, without the end-of-text token.
    pub tokens: Option<u32>,
    /// Sequences holding its tokens: rebuild these if it is deleted.
    pub sequences: Vec<u64>,
    /// The source record, when asked for.
    pub source: Option<SourceTrace>,
}

/// What the source record holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceTrace {
    /// `WARC-Record-ID` read from the file.
    pub record_id: String,
    /// Bytes of the record block.
    pub block_bytes: u64,
    /// Whether the block equals the text, when `text_exact`.
    pub matches_text: Option<bool>,
}

/// Counts bytes read through Parquet's reader.
#[derive(Clone)]
struct Counted {
    file: Arc<File>,
    len: u64,
    bytes: Arc<AtomicU64>,
    reads: Arc<AtomicU64>,
}

impl Counted {
    fn open(path: &Path, bytes: &Arc<AtomicU64>, reads: &Arc<AtomicU64>) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let len = file.metadata()?.len();
        Ok(Self {
            file: Arc::new(file),
            len,
            bytes: bytes.clone(),
            reads: reads.clone(),
        })
    }
}

impl Length for Counted {
    fn len(&self) -> u64 {
        self.len
    }
}

struct CountedRead {
    file: Arc<File>,
    offset: u64,
    bytes: Arc<AtomicU64>,
    reads: Arc<AtomicU64>,
}

impl Read for CountedRead {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = read_at(&self.file, buf, self.offset)?;
        self.offset += read as u64;
        self.bytes.fetch_add(read as u64, Ordering::Relaxed);
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(read)
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

impl ChunkReader for Counted {
    type T = CountedRead;

    fn get_read(&self, start: u64) -> parquet::errors::Result<Self::T> {
        Ok(CountedRead {
            file: self.file.clone(),
            offset: start,
            bytes: self.bytes.clone(),
            reads: self.reads.clone(),
        })
    }

    fn get_bytes(&self, start: u64, length: usize) -> parquet::errors::Result<Bytes> {
        let mut buffer = vec![0; length];
        self.get_read(start)?.read_exact(&mut buffer)?;
        Ok(buffer.into())
    }
}

/// A key to find in the first column of a sorted file.
enum Key<'a> {
    U64(u64),
    Str(&'a str),
}

impl Key<'_> {
    /// Whether a page with this min/max can hold the key.
    fn in_page(&self, index: &ColumnIndexMetaData, page: usize) -> bool {
        match (self, index) {
            (Key::U64(key), ColumnIndexMetaData::INT64(index)) => {
                match (index.min_value(page), index.max_value(page)) {
                    (Some(&min), Some(&max)) => min as u64 <= *key && *key <= max as u64,
                    _ => false,
                }
            }
            (Key::Str(key), ColumnIndexMetaData::BYTE_ARRAY(index)) => {
                match (index.min_value(page), index.max_value(page)) {
                    (Some(min), Some(max)) => min <= key.as_bytes() && key.as_bytes() <= max,
                    _ => false,
                }
            }
            // An index this code does not understand: read the page.
            _ => true,
        }
    }
}

/// Read `columns` of the rows of `path` whose pages may hold `key` in the
/// first column. The caller filters the rows exactly.
fn lookup(
    path: &Path,
    key: &Key<'_>,
    columns: &[&str],
    bytes: &Arc<AtomicU64>,
    reads: &Arc<AtomicU64>,
) -> Result<Vec<RecordBatch>> {
    let input = Counted::open(path, bytes, reads)?;
    let options = ArrowReaderOptions::new().with_page_index_policy(PageIndexPolicy::Required);
    let builder = ParquetRecordBatchReaderBuilder::try_new_with_options(input, options)
        .with_context(|| format!("read Parquet metadata from {}", path.display()))?;
    let metadata = builder.metadata().clone();
    let page_index = metadata
        .page_index()
        .with_context(|| format!("{} has no page index", path.display()))?;
    let mut selectors = Vec::new();
    for group in 0..metadata.num_row_groups() {
        let group_meta = metadata.row_group(group);
        let rows = group_meta.num_rows() as usize;
        let stats = group_meta.column(0).statistics();
        match (key, stats) {
            (Key::Str(key), Some(Statistics::ByteArray(stats))) => {
                let outside = stats
                    .min_opt()
                    .is_some_and(|min| key.as_bytes() < min.data())
                    || stats
                        .max_opt()
                        .is_some_and(|max| key.as_bytes() > max.data());
                if outside
                    || builder
                        .get_row_group_column_bloom_filter(group, 0)?
                        .is_some_and(|bloom| !bloom.check(key))
                {
                    selectors.push(RowSelector::skip(rows));
                    continue;
                }
            }
            (Key::U64(key), Some(Statistics::Int64(stats)))
                if stats.min_opt().is_some_and(|&min| *key < min as u64)
                    || stats.max_opt().is_some_and(|&max| *key > max as u64) =>
            {
                selectors.push(RowSelector::skip(rows));
                continue;
            }
            _ => {}
        }
        let (Some(index), Some(offsets)) = (
            page_index.column_index(group, 0),
            page_index.offset_index(group, 0),
        ) else {
            selectors.push(RowSelector::select(rows));
            continue;
        };
        let pages = offsets.page_locations();
        for (page, location) in pages.iter().enumerate() {
            let first = location.first_row_index as usize;
            let end = pages
                .get(page + 1)
                .map_or(rows, |next| next.first_row_index as usize);
            selectors.push(if key.in_page(index, page) {
                RowSelector::select(end - first)
            } else {
                RowSelector::skip(end - first)
            });
        }
    }
    read_selected(builder, columns, selectors, path)
}

fn read_selected(
    builder: ParquetRecordBatchReaderBuilder<Counted>,
    columns: &[&str],
    selectors: Vec<RowSelector>,
    path: &Path,
) -> Result<Vec<RecordBatch>> {
    let schema = builder.schema().clone();
    let indices = columns
        .iter()
        .map(|name| {
            schema
                .index_of(name)
                .with_context(|| format!("{}: missing column {name:?}", path.display()))
        })
        .collect::<Result<Vec<_>>>()?;
    let mask = ProjectionMask::roots(builder.parquet_schema(), indices);
    let selection = RowSelection::from(selectors);
    if !selection.selects_any() {
        return Ok(Vec::new());
    }
    builder
        .with_projection(mask)
        .with_row_selection(selection)
        .with_batch_size(1_024)
        .build()
        .with_context(|| format!("read {}", path.display()))?
        .map(|batch| batch.with_context(|| format!("read {}", path.display())))
        .collect()
}

/// Read row `row` of `columns` from `path` through its offset index.
fn row(
    path: &Path,
    row: u64,
    columns: &[&str],
    bytes: &Arc<AtomicU64>,
    reads: &Arc<AtomicU64>,
) -> Result<RecordBatch> {
    let input = Counted::open(path, bytes, reads)?;
    let options = ArrowReaderOptions::new().with_page_index_policy(PageIndexPolicy::Optional);
    let builder = ParquetRecordBatchReaderBuilder::try_new_with_options(input, options)
        .with_context(|| format!("read Parquet metadata from {}", path.display()))?;
    let total = builder.metadata().file_metadata().num_rows() as u64;
    anyhow::ensure!(row < total, "{} has no row {row}", path.display());
    let mut selectors = vec![RowSelector::select(1)];
    if row > 0 {
        selectors.insert(0, RowSelector::skip(row as usize));
    }
    let rest = total - row - 1;
    if rest > 0 {
        selectors.push(RowSelector::skip(rest as usize));
    }
    let batches = read_selected(builder, columns, selectors, path)?;
    batches
        .into_iter()
        .find(|batch| batch.num_rows() == 1)
        .with_context(|| format!("{}: row {row} not read", path.display()))
}

/// The lineage run's files and the chain they came from.
struct Run {
    spans: PathBuf,
    lineage: PathBuf,
    /// The tokenize input's documents.
    documents: PathBuf,
    /// Ingest source paths, by `source_file`.
    sources: Vec<String>,
}

impl Run {
    fn open(path: &Path) -> Result<Self> {
        let read = |path: &Path| -> Result<Value> {
            serde_json::from_slice(
                &std::fs::read(path).with_context(|| format!("read {}", path.display()))?,
            )
            .with_context(|| format!("parse {}", path.display()))
        };
        let manifest = read(&path.join("manifest.json"))?;
        anyhow::ensure!(
            manifest.get("operation").and_then(Value::as_str) == Some("lineage"),
            "{} is not a `galactus lineage` run",
            path.display()
        );
        let chain: Vec<PathBuf> = manifest
            .get("chain")
            .and_then(Value::as_array)
            .context("manifest has no chain")?
            .iter()
            .filter_map(|run| run.get("path").and_then(Value::as_str).map(PathBuf::from))
            .collect();
        anyhow::ensure!(chain.len() >= 3, "chain is too short");
        let input = &chain[chain.len() - 3];
        let input_manifest = read(&input.join("manifest.json"))?;
        let documents = input.join(
            input_manifest
                .get("documents")
                .and_then(Value::as_str)
                .unwrap_or("documents.parquet"),
        );
        let ingest = read(&chain[0].join("manifest.json"))?;
        let sources = ingest
            .get("sources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| s.get("path").and_then(Value::as_str).map(str::to_owned))
            .collect();
        Ok(Self {
            spans: path.join(SPANS),
            lineage: path.join(LINEAGE),
            documents,
            sources,
        })
    }
}

const SPAN_COLUMNS: [&str; 8] = [
    "sequence_id",
    "seq_offset",
    "length",
    "doc_id",
    "doc_offset",
    "byte_start",
    "byte_end",
    "eos",
];

const LINEAGE_COLUMNS: [&str; 15] = [
    "doc_id",
    "source_file",
    "source_row",
    "record_id",
    "url",
    "record_offset",
    "record_length",
    "text_bytes",
    "text_exact",
    "end_state",
    "end_stage",
    "decisions",
    "input_row",
    "tokens",
    "sequences",
];

fn spans_of(batches: &[RecordBatch], keep: impl Fn(u64, &str) -> bool) -> Vec<SpanTrace> {
    let mut spans = Vec::new();
    for batch in batches {
        let col = |i: usize| batch.column(i);
        let sequence = col(0).as_primitive::<UInt64Type>();
        let seq_offset = col(1).as_primitive::<UInt32Type>();
        let length = col(2).as_primitive::<UInt32Type>();
        let doc_id = col(3).as_string::<i32>();
        let doc_offset = col(4).as_primitive::<UInt32Type>();
        let byte_start = col(5).as_primitive::<UInt64Type>();
        let byte_end = col(6).as_primitive::<UInt64Type>();
        let eos = col(7).as_boolean();
        for i in 0..batch.num_rows() {
            if keep(sequence.value(i), doc_id.value(i)) {
                spans.push(SpanTrace {
                    sequence_id: sequence.value(i),
                    seq_offset: seq_offset.value(i),
                    length: length.value(i),
                    doc_id: doc_id.value(i).to_owned(),
                    doc_offset: doc_offset.value(i),
                    byte_start: byte_start.value(i),
                    byte_end: byte_end.value(i),
                    eos: eos.value(i),
                    preview: String::new(),
                });
            }
        }
    }
    spans
}

fn document_of(batches: &[RecordBatch], doc_id: &str, sources: &[String]) -> Option<DocumentTrace> {
    for batch in batches {
        let ids = batch.column(0).as_string::<i32>();
        let Some(i) = (0..batch.num_rows()).find(|&i| ids.value(i) == doc_id) else {
            continue;
        };
        let col = |n: usize| batch.column(n);
        let opt_u64 = |n: usize| {
            let c = col(n).as_primitive::<UInt64Type>();
            c.is_valid(i).then(|| c.value(i))
        };
        let opt_str = |n: usize| {
            let c = col(n).as_string::<i32>();
            c.is_valid(i).then(|| c.value(i).to_owned())
        };
        let source_file = {
            let c = col(1).as_primitive::<UInt32Type>();
            c.is_valid(i).then(|| c.value(i))
        };
        let exact = col(8).as_boolean();
        let end_state = col(9).as_dictionary::<arrow_array::types::Int8Type>();
        let state_values = end_state.values().as_string::<i32>();
        let state = state_values
            .value(end_state.keys().value(i) as usize)
            .to_owned();
        let decisions = col(11).as_list::<i32>().value(i);
        let decisions = decisions.as_struct();
        let stages = decisions.column(0).as_string::<i32>();
        let runs = decisions.column(1).as_primitive::<UInt16Type>();
        let kept = decisions.column(2).as_boolean();
        let reasons = decisions.column(3).as_string::<i32>();
        let reps = decisions.column(4).as_string::<i32>();
        let tokens = col(13).as_primitive::<UInt32Type>();
        let sequences = col(14).as_list::<i32>();
        return Some(DocumentTrace {
            doc_id: doc_id.to_owned(),
            source_path: source_file.and_then(|f| sources.get(f as usize).cloned()),
            source_row: col(2).as_primitive::<UInt64Type>().value(i),
            record_id: opt_str(3),
            url: opt_str(4),
            record_offset: opt_u64(5),
            record_length: opt_u64(6),
            text_bytes: opt_u64(7),
            text_exact: exact.is_valid(i).then(|| exact.value(i)),
            end_state: state,
            end_stage: opt_str(10),
            decisions: (0..decisions.len())
                .map(|d| DecisionTrace {
                    stage: stages.value(d).to_owned(),
                    run: runs.value(d),
                    kept: kept.value(d),
                    reason: reasons.is_valid(d).then(|| reasons.value(d).to_owned()),
                    representative_doc_id: reps.is_valid(d).then(|| reps.value(d).to_owned()),
                })
                .collect(),
            input_row: opt_u64(12),
            tokens: tokens.is_valid(i).then(|| tokens.value(i)),
            sequences: if sequences.is_valid(i) {
                sequences
                    .value(i)
                    .as_primitive::<UInt64Type>()
                    .values()
                    .to_vec()
            } else {
                Vec::new()
            },
            source: None,
        });
    }
    None
}

/// Answer one trace from a lineage run.
///
/// # Errors
///
/// [`TraceError::NotLineage`] when `lineage_run` is not a completed lineage
/// run; [`TraceError::NotFound`] for an unknown key;
/// [`TraceError::SourceChanged`] when `options.source` finds a record that
/// differs from what was ingested; [`TraceError::Io`] otherwise.
pub fn trace(
    lineage_run: &Path,
    target: &TraceTarget,
    options: TraceOptions,
) -> Result<Trace, TraceError> {
    let start = Instant::now();
    let run = Run::open(lineage_run).map_err(TraceError::NotLineage)?;
    let bytes = Arc::new(AtomicU64::new(0));
    let reads = Arc::new(AtomicU64::new(0));
    let io = TraceError::Io;
    let (sequence_id, mut spans, doc_ids) = match target {
        TraceTarget::Sequence(id) => {
            let batches =
                lookup(&run.spans, &Key::U64(*id), &SPAN_COLUMNS, &bytes, &reads).map_err(io)?;
            let spans = spans_of(&batches, |s, _| s == *id);
            if spans.is_empty() {
                return Err(TraceError::NotFound(format!("sequence {id}")));
            }
            let mut ids: Vec<String> = Vec::new();
            for span in &spans {
                if !ids.contains(&span.doc_id) {
                    ids.push(span.doc_id.clone());
                }
            }
            (Some(*id), spans, ids)
        }
        TraceTarget::Document(doc_id) => (None, Vec::new(), vec![doc_id.clone()]),
    };
    let mut documents = Vec::new();
    for doc_id in &doc_ids {
        let batches = lookup(
            &run.lineage,
            &Key::Str(doc_id),
            &LINEAGE_COLUMNS,
            &bytes,
            &reads,
        )
        .map_err(io)?;
        let document = document_of(&batches, doc_id, &run.sources)
            .ok_or_else(|| TraceError::NotFound(format!("document {doc_id}")))?;
        documents.push(document);
    }
    if let TraceTarget::Document(doc_id) = target {
        for &sequence in &documents[0].sequences {
            let batches = lookup(
                &run.spans,
                &Key::U64(sequence),
                &SPAN_COLUMNS,
                &bytes,
                &reads,
            )
            .map_err(io)?;
            spans.extend(spans_of(&batches, |s, d| s == sequence && d == doc_id));
        }
    }
    let mut source_bytes = 0;
    for document in &mut documents {
        let input_row = document
            .input_row
            .filter(|_| options.preview_bytes > 0 || options.source);
        let text_batch = input_row
            .map(|input_row| {
                row(
                    &run.documents,
                    input_row,
                    &["doc_id", "text"],
                    &bytes,
                    &reads,
                )
            })
            .transpose()
            .map_err(io)?;
        let text = if let Some(batch) = &text_batch {
            let text_column = |name: &str| {
                batch
                    .column_by_name(name)
                    .and_then(|c| c.as_string_opt::<i32>())
                    .with_context(|| format!("{}: no UTF-8 {name:?}", run.documents.display()))
                    .map_err(TraceError::Io)
            };
            let found = text_column("doc_id")?.value(0);
            if found != document.doc_id {
                return Err(TraceError::Io(anyhow::anyhow!(
                    "row {} of {} is {found}, not {}",
                    input_row.expect("a text batch was read from a row"),
                    run.documents.display(),
                    document.doc_id
                )));
            }
            let text = text_column("text")?.value(0).as_bytes();
            for span in spans.iter_mut().filter(|s| s.doc_id == document.doc_id) {
                let range = usize::try_from(span.byte_start)
                    .ok()
                    .zip(usize::try_from(span.byte_end).ok());
                let slice = range
                    .and_then(|(start, end)| text.get(start..end))
                    .with_context(|| {
                        format!(
                            "invalid byte range {}..{} for document {} ({} bytes)",
                            span.byte_start,
                            span.byte_end,
                            document.doc_id,
                            text.len()
                        )
                    })
                    .map_err(io)?;
                span.preview =
                    String::from_utf8_lossy(&slice[..slice.len().min(options.preview_bytes)])
                        .into_owned();
            }
            Some(text)
        } else {
            None
        };
        if options.source {
            let source = read_source(document, text).map_err(|error| match error {
                SourceError::Changed(reason) => TraceError::SourceChanged(reason),
                SourceError::Io(error) => TraceError::Io(error),
            })?;
            if let Some((source, read)) = source {
                source_bytes += read;
                document.source = Some(source);
            }
        }
    }
    Ok(Trace {
        sequence_id,
        spans,
        documents,
        io: TraceIo {
            parquet_bytes: bytes.load(Ordering::Relaxed),
            source_bytes,
            reads: reads.load(Ordering::Relaxed),
            seconds: start.elapsed().as_secs_f64(),
        },
    })
}

enum SourceError {
    Changed(String),
    Io(anyhow::Error),
}

/// Read the document's gzip member and compare its record with the text.
fn read_source(
    document: &DocumentTrace,
    text: Option<&[u8]>,
) -> std::result::Result<Option<(SourceTrace, u64)>, SourceError> {
    let (Some(path), Some(offset), Some(length)) = (
        document.source_path.as_deref(),
        document.record_offset,
        document.record_length,
    ) else {
        return Ok(None);
    };
    let mut file = File::open(path)
        .with_context(|| format!("open {path}"))
        .map_err(SourceError::Io)?;
    file.seek(SeekFrom::Start(offset))
        .with_context(|| format!("seek {path} to byte {offset}"))
        .map_err(SourceError::Io)?;
    let mut reader = MemberReader::new(BufReader::new(file.take(length)));
    let mut record = Record::default();
    let member = reader
        .next_into(&mut record)
        .map_err(|error| SourceError::Changed(format!("{path} at byte {offset}: {error:#}")))?
        .ok_or_else(|| SourceError::Changed(format!("{path} at byte {offset}: no record")))?;
    if member.length != length {
        return Err(SourceError::Changed(format!(
            "{path} at byte {offset} has a {}-byte member, expected {length}",
            member.length
        )));
    }
    if document.record_id.as_deref() != Some(record.record_id.as_str()) {
        return Err(SourceError::Changed(format!(
            "{path} at byte {offset} holds {}, not {:?}",
            record.record_id, document.record_id
        )));
    }
    let matches_text = text
        .filter(|_| document.text_exact == Some(true))
        .map(|text| record.block == text);
    if matches_text == Some(false) {
        return Err(SourceError::Changed(format!(
            "{path} at byte {offset} has different text for {}",
            document.doc_id
        )));
    }
    Ok(Some((
        SourceTrace {
            record_id: record.record_id.clone(),
            block_bytes: record.block.len() as u64,
            matches_text,
        },
        length,
    )))
}
