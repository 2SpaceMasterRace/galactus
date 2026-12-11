//! Merge a run chain into one lineage table (R8).
//!
//! `galactus lineage` starts at a `pack` run, follows each manifest's
//! `input` back to `ingest`, and checks every link: the file a stage read
//! (`input_file`) must still have the SHA-256 it recorded (`input_sha256`),
//! and every other file lineage reads must match its run's `files` digest.
//! It then replays the chain's decisions through a [`Ledger`], which enforces
//! conservation, and writes:
//!
//! - `lineage.parquet`: one row per ingested document, sorted by `doc_id`,
//!   with a bloom filter on `doc_id` and pages of [`PAGE_ROWS`] rows, so a
//!   point lookup reads one page per column;
//! - `spans.parquet`: the pack run's spans sorted by `(sequence_id,
//!   seq_offset)`, plus the UTF-8 byte range each span covers in its
//!   document's text.
//!
//! # Conservation
//!
//! Every ingested document ends in exactly one state: dropped by exactly one
//! stage, or packed with every token, its end-of-text token included, in
//! exactly one span. Every valid token of every sequence is in exactly one
//! span, and that span holds its document's tokens. Any break fails the run
//! with a [`ConservationError`] naming the document, or the sequence and
//! token offset.
//!
//! # Byte offsets
//!
//! The tokenizer must be byte-level BPE with no normalizer, as `galactus
//! tokenize` trains it: then every token decodes to a fixed byte string, and
//! the byte offset of token `i` is the sum of the byte lengths of tokens
//! `0..i`. No re-encoding is needed. The decoded length and fingerprint
//! must match the original text. A span edge can fall inside a multi-byte
//! UTF-8 character, because byte-level tokens can split one.
//!
//! # Memory
//!
//! The ledger holds every document's ID and decisions, and every span: about
//! 200 bytes per document plus 64 per span, 0.2 GB for the 590,913 documents
//! of the R5 chain. Tokens and sequences stream one batch at a time.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use arrow_array::builder::{
    BooleanBuilder, ListBuilder, StringBuilder, StringDictionaryBuilder, StructBuilder,
    UInt16Builder, UInt32Builder, UInt64Builder,
};
use arrow_array::cast::AsArray;
use arrow_array::types::{Int8Type, UInt32Type, UInt64Type};
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, Fields, Schema, SchemaRef};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use parquet::file::properties::WriterPropertiesBuilder;
use parquet::schema::types::ColumnPath;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use xxhash_rust::xxh3::xxh3_64;

use crate::cache::sha256_file;
use crate::output::{Event, RunOutput, finish_parquet};

const STAGE: &str = "lineage";
pub(crate) const LINEAGE: &str = "lineage.parquet";
pub(crate) const SPANS: &str = "spans.parquet";
/// Rows per Parquet page in the lineage outputs. A point lookup reads one
/// page per projected column: about 1,024 × 90 bytes of `doc_id` before
/// compression.
pub(crate) const PAGE_ROWS: usize = 1_024;
/// Rows per row group. Each row group carries its own `doc_id` bloom filter.
const GROUP_ROWS: usize = 64 * 1_024;
/// Bloom filter false-positive rate per row group.
const BLOOM_FPP: f64 = 0.01;

/// Options for [`lineage`].
#[derive(Clone, Copy, Debug, Serialize)]
pub struct LineageOptions {
    /// Rows per read batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
}

impl Default for LineageOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
        }
    }
}

/// The step a lineage build is on.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineagePhase {
    /// Hashing the chain's files.
    Verify,
    /// Reading documents and decisions.
    Decisions,
    /// Reading sequences.
    Sequences,
    /// Reading every document's tokens.
    Tokens,
    /// Writing the outputs.
    Write,
}

/// Progress through one phase.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LineageProgress {
    /// The current phase.
    pub phase: LineagePhase,
    /// Units done in this phase (bytes for `Verify`, rows otherwise).
    pub done: u64,
    /// Units in this phase.
    pub total: u64,
}

/// Counts and timings of a committed lineage run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LineageStats {
    /// Runs in the chain, `ingest` first.
    pub chain: Vec<String>,
    /// Documents ingested.
    pub documents: u64,
    /// Documents with every token in a span.
    pub packed: u64,
    /// Documents dropped, by stage.
    pub dropped: BTreeMap<String, u64>,
    /// Packed documents whose text an edit stage changed; their byte
    /// offsets describe the edited text, not the source record.
    pub edited: u64,
    /// Packed documents whose text is not the source record byte for byte.
    pub inexact: u64,
    /// Sequences.
    pub sequences: u64,
    /// Spans.
    pub spans: u64,
    /// Valid tokens in sequences, equal to the packed documents' tokens plus
    /// one end-of-text token each.
    pub tokens: u64,
    /// Bytes hashed to check the chain.
    pub verified_bytes: u64,
    /// Seconds hashing the chain.
    pub verify_seconds: f64,
    /// Seconds reading and checking.
    pub build_seconds: f64,
    /// Seconds writing.
    pub write_seconds: f64,
    /// Bytes of `lineage.parquet`.
    pub lineage_bytes: u64,
    /// Bytes of `spans.parquet`.
    pub spans_bytes: u64,
    /// Total seconds.
    pub elapsed_seconds: f64,
}

/// Why a lineage run could not complete. Each variant asks for a different
/// action: fix or rerun the chain, report a pipeline bug, or retry.
#[derive(Debug)]
pub enum LineageError {
    /// The requested read batch exceeds the supported number of rows.
    BatchRows(usize),
    /// The chain cannot be trusted as given; rerun or restore the named run.
    Chain(ChainError),
    /// The chain is intact but does not conserve documents or tokens: a bug
    /// in the stage that wrote it.
    Conservation(ConservationError),
    /// Reading or writing failed; retrying writes a fresh run.
    Run(anyhow::Error),
}

impl fmt::Display for LineageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BatchRows(rows) => write!(
                f,
                "batch rows must be at most {} (got {rows})",
                crate::ingest::MAX_BATCH_ROWS
            ),
            Self::Chain(error) => error.fmt(f),
            Self::Conservation(error) => error.fmt(f),
            Self::Run(_) => f.write_str("lineage run failed"),
        }
    }
}

impl std::error::Error for LineageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Run(error) => Some(error.as_ref()),
            Self::BatchRows(_) | Self::Chain(_) | Self::Conservation(_) => None,
        }
    }
}

impl From<ConservationError> for LineageError {
    fn from(error: ConservationError) -> Self {
        Self::Conservation(error)
    }
}

impl From<ChainError> for LineageError {
    fn from(error: ChainError) -> Self {
        Self::Chain(error)
    }
}

/// A run chain that cannot be followed or trusted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChainError {
    /// The run has no readable `manifest.json`: it is missing, incomplete or
    /// was moved.
    MissingManifest {
        /// The run directory.
        run: PathBuf,
    },
    /// The run's operation cannot appear at this point of a chain.
    Unsupported {
        /// The run directory.
        run: PathBuf,
        /// Its operation.
        operation: String,
        /// What was expected here.
        expected: &'static str,
    },
    /// The manifest predates file digests; rerun the stage.
    Unpinned {
        /// The run directory.
        run: PathBuf,
    },
    /// A stage points back to a run already in the chain.
    Cycle {
        /// The repeated run.
        run: PathBuf,
    },
    /// A file no longer has the digest its manifest, or its reader's, recorded.
    DigestMismatch {
        /// The run directory holding the file.
        run: PathBuf,
        /// The file name.
        file: String,
        /// The recorded SHA-256.
        expected: String,
        /// The SHA-256 now.
        actual: String,
    },
    /// The tokenizer's tokens do not map to fixed byte strings.
    Tokenizer {
        /// The run directory holding `tokenizer.json`.
        run: PathBuf,
        /// What is wrong.
        reason: String,
    },
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingManifest { run } => {
                write!(
                    f,
                    "{}: no manifest.json; the run is incomplete or was moved",
                    run.display()
                )
            }
            Self::Unsupported {
                run,
                operation,
                expected,
            } => write!(
                f,
                "{}: a {operation:?} run where the chain needs {expected}",
                run.display()
            ),
            Self::Unpinned { run } => write!(
                f,
                "{}: the manifest has no file digests; rerun this stage with this version of galactus",
                run.display()
            ),
            Self::Cycle { run } => write!(f, "{}: cycle in the manifest chain", run.display()),
            Self::DigestMismatch {
                run,
                file,
                expected,
                actual,
            } => write!(
                f,
                "{}: {file} has SHA-256 {actual}, but the chain recorded {expected}; it changed after it was written",
                run.display()
            ),
            Self::Tokenizer { run, reason } => {
                write!(f, "{}: tokenizer.json: {reason}", run.display())
            }
        }
    }
}

impl std::error::Error for ChainError {}

/// A document or token that does not end in exactly one state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConservationError {
    /// A document's decisions or spans are wrong.
    Document {
        /// The document.
        doc_id: String,
        /// What is wrong.
        problem: DocumentProblem,
    },
    /// A valid token of a sequence is wrong.
    Token {
        /// The sequence.
        sequence_id: u64,
        /// Zero-based token offset in the sequence.
        offset: u32,
        /// What is wrong.
        problem: TokenProblem,
    },
}

/// How a document breaks conservation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DocumentProblem {
    /// A stage names a document the chain never ingested.
    Unknown {
        /// The stage.
        stage: String,
    },
    /// The document appears twice in one stage, or after it was dropped.
    Repeated {
        /// The stage.
        stage: String,
    },
    /// The stage saw the document but recorded no decision for it.
    Undecided {
        /// The stage.
        stage: String,
    },
    /// The document survived every stage but has no tokens.
    NotTokenized,
    /// Token `token` (the end-of-text token is the last) is in no span.
    Uncovered {
        /// Zero-based token offset in the document.
        token: u32,
    },
    /// Token `token` is in more than one span.
    CoveredTwice {
        /// Zero-based token offset in the document.
        token: u32,
    },
    /// The tokens decode to a different number of bytes than the text.
    Bytes {
        /// Bytes of text.
        text: u64,
        /// Bytes the tokens decode to.
        tokens: u64,
    },
    /// Decoded bytes differ from the text or a token has no byte representation.
    TextMismatch,
}

/// How a sequence token breaks conservation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenProblem {
    /// The token is in no span.
    Uncovered,
    /// The token is in more than one span.
    CoveredTwice,
    /// A span runs past the sequence's valid tokens.
    PastEnd {
        /// The sequence's valid tokens.
        valid: u32,
    },
    /// The span starting here holds other tokens than its document has at
    /// that offset.
    Mismatch {
        /// The span's document.
        doc_id: String,
    },
    /// A span names a sequence that `sequences.parquet` does not hold.
    MissingSequence,
}

impl fmt::Display for ConservationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document { doc_id, problem } => {
                write!(f, "document {doc_id}: ")?;
                match problem {
                    DocumentProblem::Unknown { stage } => {
                        write!(f, "{stage} names it, but it was never ingested")
                    }
                    DocumentProblem::Repeated { stage } => {
                        write!(f, "{stage} lists it twice, or after it was dropped")
                    }
                    DocumentProblem::Undecided { stage } => {
                        write!(f, "{stage} read it but recorded no decision")
                    }
                    DocumentProblem::NotTokenized => {
                        f.write_str("survived every stage but has no tokens")
                    }
                    DocumentProblem::Uncovered { token } => {
                        write!(f, "token {token} is in no span")
                    }
                    DocumentProblem::CoveredTwice { token } => {
                        write!(f, "token {token} is in more than one span")
                    }
                    DocumentProblem::Bytes { text, tokens } => write!(
                        f,
                        "its tokens decode to {tokens} bytes, but its text has {text}"
                    ),
                    DocumentProblem::TextMismatch => {
                        f.write_str("its tokens do not decode to its text")
                    }
                }
            }
            Self::Token {
                sequence_id,
                offset,
                problem,
            } => {
                write!(f, "sequence {sequence_id}, token {offset}: ")?;
                match problem {
                    TokenProblem::Uncovered => f.write_str("in no span"),
                    TokenProblem::CoveredTwice => f.write_str("in more than one span"),
                    TokenProblem::PastEnd { valid } => {
                        write!(f, "a span runs past the {valid} valid tokens")
                    }
                    TokenProblem::Mismatch { doc_id } => write!(
                        f,
                        "the span starting here does not hold the tokens of {doc_id}"
                    ),
                    TokenProblem::MissingSequence => {
                        f.write_str("a span names a sequence that sequences.parquet lacks")
                    }
                }
            }
        }
    }
}

impl std::error::Error for ConservationError {}

// ---------------------------------------------------------------------------
// The ledger: pure, in-memory conservation bookkeeping.
// ---------------------------------------------------------------------------

/// Where a document ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum End {
    /// Not dropped (yet).
    Alive,
    /// Dropped by this stage index.
    Dropped(u16),
}

/// One stage's decision on one document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Decision {
    pub(crate) stage: u16,
    pub(crate) kept: bool,
    pub(crate) reason: Option<Box<str>>,
    pub(crate) representative: Option<Box<str>>,
}

/// Everything the ledger knows about one document.
#[derive(Clone, Debug)]
pub(crate) struct Doc {
    pub(crate) doc_id: Box<str>,
    pub(crate) end: End,
    pub(crate) decisions: Vec<Decision>,
    pub(crate) edited: bool,
    /// Row in the tokenize input's documents, and its text length.
    pub(crate) input: Option<(u64, u64)>,
    /// Tokens, without the end-of-text token.
    pub(crate) tokens: Option<u32>,
    /// Indices into the ledger's spans.
    pub(crate) spans: Vec<u32>,
}

/// One span, with what the ledger learned about it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SpanRow {
    pub(crate) sequence_id: u64,
    pub(crate) doc: u32,
    pub(crate) doc_offset: u32,
    pub(crate) seq_offset: u32,
    pub(crate) length: u32,
    /// xxh3 of the span's tokens as the sequence holds them.
    pub(crate) hash: Option<u64>,
    pub(crate) byte_start: u64,
    pub(crate) byte_end: u64,
    pub(crate) eos: bool,
}

/// Conservation bookkeeping for one chain, fed in chain order:
/// [`Ledger::new`] with the ingested documents, then for each document
/// stage [`Ledger::stage`], [`Ledger::decide`] per row and
/// [`Ledger::close_stage`]; then [`Ledger::tokenize_input`] per row and
/// [`Ledger::close_tokenize_input`]; [`Ledger::span`] per span in
/// `(sequence_id, seq_offset)` order; [`Ledger::sequence`] per sequence in
/// ID order; [`Ledger::document`] per tokenized document; and
/// [`Ledger::finish`]. Every method is pure: values in, values out.
pub(crate) struct Ledger {
    pub(crate) stages: Vec<(String, bool)>,
    pub(crate) docs: Vec<Doc>,
    index: HashMap<Box<str>, u32>,
    pub(crate) spans: Vec<SpanRow>,
    sequences_seen: u64,
    scratch: Vec<u8>,
    with_eos: Vec<u32>,
}

type Conserved<T = ()> = std::result::Result<T, ConservationError>;

fn document_error(doc_id: &str, problem: DocumentProblem) -> ConservationError {
    ConservationError::Document {
        doc_id: doc_id.to_owned(),
        problem,
    }
}

fn hash_tokens(scratch: &mut Vec<u8>, tokens: &[u32]) -> u64 {
    scratch.clear();
    for token in tokens {
        scratch.extend_from_slice(&token.to_le_bytes());
    }
    xxh3_64(scratch)
}

impl Ledger {
    pub(crate) fn new(doc_ids: impl IntoIterator<Item = String>) -> Conserved<Self> {
        let mut ledger = Self {
            stages: Vec::new(),
            docs: Vec::new(),
            index: HashMap::new(),
            spans: Vec::new(),
            sequences_seen: 0,
            scratch: Vec::new(),
            with_eos: Vec::new(),
        };
        for doc_id in doc_ids {
            let doc_id: Box<str> = doc_id.into();
            let ordinal = u32::try_from(ledger.docs.len()).expect("at most 2^32 documents");
            if ledger.index.insert(doc_id.clone(), ordinal).is_some() {
                return Err(document_error(
                    &doc_id,
                    DocumentProblem::Repeated {
                        stage: "ingest".to_owned(),
                    },
                ));
            }
            ledger.docs.push(Doc {
                doc_id,
                end: End::Alive,
                decisions: Vec::new(),
                edited: false,
                input: None,
                tokens: None,
                spans: Vec::new(),
            });
        }
        Ok(ledger)
    }

    fn find(&self, doc_id: &str, stage: &str) -> Conserved<u32> {
        self.index.get(doc_id).copied().ok_or_else(|| {
            document_error(
                doc_id,
                DocumentProblem::Unknown {
                    stage: stage.to_owned(),
                },
            )
        })
    }

    /// Start a document stage. `edits` is true for a stage whose kept rows
    /// with a reason had their text changed (`lines`).
    pub(crate) fn stage(&mut self, name: &str, edits: bool) -> u16 {
        self.stages.push((name.to_owned(), edits));
        u16::try_from(self.stages.len() - 1).expect("at most 2^16 stages")
    }

    pub(crate) fn decide(
        &mut self,
        stage: u16,
        doc_id: &str,
        kept: bool,
        reason: Option<&str>,
        representative: Option<&str>,
    ) -> Conserved {
        let name = &self.stages[usize::from(stage)].0;
        let ordinal = self.find(doc_id, name)?;
        let edits = self.stages[usize::from(stage)].1;
        let doc = &mut self.docs[ordinal as usize];
        if doc.end != End::Alive || doc.decisions.last().is_some_and(|d| d.stage == stage) {
            return Err(document_error(
                doc_id,
                DocumentProblem::Repeated {
                    stage: name.clone(),
                },
            ));
        }
        doc.decisions.push(Decision {
            stage,
            kept,
            reason: reason.map(Into::into),
            representative: representative.map(Into::into),
        });
        if !kept {
            doc.end = End::Dropped(stage);
        } else if edits && reason.is_some() {
            doc.edited = true;
        }
        Ok(())
    }

    /// Every document alive when `stage` ran has a decision from it.
    pub(crate) fn close_stage(&self, stage: u16) -> Conserved {
        for doc in &self.docs {
            let alive_before = match doc.end {
                End::Alive => true,
                End::Dropped(at) => at >= stage,
            };
            if alive_before && !doc.decisions.iter().any(|d| d.stage == stage) {
                return Err(document_error(
                    &doc.doc_id,
                    DocumentProblem::Undecided {
                        stage: self.stages[usize::from(stage)].0.clone(),
                    },
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn tokenize_input(&mut self, row: u64, doc_id: &str, text_bytes: u64) -> Conserved {
        let ordinal = self.find(doc_id, "tokenize")?;
        let doc = &mut self.docs[ordinal as usize];
        if doc.end != End::Alive || doc.input.is_some() {
            return Err(document_error(
                doc_id,
                DocumentProblem::Repeated {
                    stage: "tokenize".to_owned(),
                },
            ));
        }
        doc.input = Some((row, text_bytes));
        Ok(())
    }

    pub(crate) fn close_tokenize_input(&self) -> Conserved {
        match self
            .docs
            .iter()
            .find(|doc| doc.end == End::Alive && doc.input.is_none())
        {
            Some(doc) => Err(document_error(&doc.doc_id, DocumentProblem::NotTokenized)),
            None => Ok(()),
        }
    }

    /// Add a span; spans must come sorted by `(sequence_id, seq_offset)`.
    pub(crate) fn span(
        &mut self,
        sequence_id: u64,
        doc_id: &str,
        doc_offset: u32,
        seq_offset: u32,
        length: u32,
    ) -> Conserved {
        let ordinal = self.find(doc_id, "pack")?;
        if self.docs[ordinal as usize].input.is_none() {
            return Err(document_error(
                doc_id,
                DocumentProblem::Repeated {
                    stage: "pack".to_owned(),
                },
            ));
        }
        let index = u32::try_from(self.spans.len()).expect("at most 2^32 spans");
        if let Some(last) = self.spans.last() {
            let order = (last.sequence_id, last.seq_offset).cmp(&(sequence_id, seq_offset));
            if order.is_ge() {
                // Out of order or a repeated start: the same token twice.
                return Err(ConservationError::Token {
                    sequence_id,
                    offset: seq_offset,
                    problem: TokenProblem::CoveredTwice,
                });
            }
        }
        self.spans.push(SpanRow {
            sequence_id,
            doc: ordinal,
            doc_offset,
            seq_offset,
            length,
            hash: None,
            byte_start: 0,
            byte_end: 0,
            eos: false,
        });
        self.docs[ordinal as usize].spans.push(index);
        Ok(())
    }

    fn sequence_spans(&self, sequence_id: u64) -> std::ops::Range<usize> {
        let start = self
            .spans
            .partition_point(|span| span.sequence_id < sequence_id);
        let len = self.spans[start..].partition_point(|span| span.sequence_id == sequence_id);
        start..start + len
    }

    /// Check one sequence's spans tile its valid tokens, and remember each
    /// span's token hash. Sequences must come in ID order from 0.
    pub(crate) fn sequence(&mut self, sequence_id: u64, valid: &[u32]) -> Conserved {
        if sequence_id != self.sequences_seen {
            return Err(ConservationError::Token {
                sequence_id: self.sequences_seen,
                offset: 0,
                problem: TokenProblem::MissingSequence,
            });
        }
        self.sequences_seen += 1;
        let valid_len = u32::try_from(valid.len()).expect("sequence length fits u32");
        let mut expect = 0_u32;
        for i in self.sequence_spans(sequence_id) {
            let span = &self.spans[i];
            let token = |offset, problem| ConservationError::Token {
                sequence_id,
                offset,
                problem,
            };
            if span.seq_offset > expect {
                return Err(token(expect, TokenProblem::Uncovered));
            }
            if span.seq_offset < expect {
                return Err(token(span.seq_offset, TokenProblem::CoveredTwice));
            }
            let Some(end) = span
                .seq_offset
                .checked_add(span.length)
                .filter(|&end| end <= valid_len)
            else {
                return Err(token(
                    span.seq_offset,
                    TokenProblem::PastEnd { valid: valid_len },
                ));
            };
            let hash = hash_tokens(
                &mut self.scratch,
                &valid[span.seq_offset as usize..end as usize],
            );
            self.spans[i].hash = Some(hash);
            expect = end;
        }
        if expect < valid_len {
            return Err(ConservationError::Token {
                sequence_id,
                offset: expect,
                problem: TokenProblem::Uncovered,
            });
        }
        Ok(())
    }

    /// Check one document's tokens against its spans and record each span's
    /// byte range. `token_bytes[id]` is the UTF-8 byte length token `id`
    /// decodes to; `eos` decodes to none.
    pub(crate) fn document(
        &mut self,
        doc_id: &str,
        tokens: &[u32],
        eos: u32,
        token_bytes: &[u32],
    ) -> Conserved {
        let ordinal = self.find(doc_id, "tokenize")?;
        let doc = &self.docs[ordinal as usize];
        let Some((_, text_bytes)) = doc.input else {
            return Err(document_error(
                doc_id,
                DocumentProblem::Repeated {
                    stage: "tokenize".to_owned(),
                },
            ));
        };
        if doc.tokens.is_some() {
            return Err(document_error(
                doc_id,
                DocumentProblem::Repeated {
                    stage: "tokenize".to_owned(),
                },
            ));
        }
        let mut spans = doc.spans.clone();
        spans.sort_unstable_by_key(|&i| self.spans[i as usize].doc_offset);
        self.with_eos.clear();
        self.with_eos.extend_from_slice(tokens);
        self.with_eos.push(eos);
        let total = u32::try_from(self.with_eos.len()).expect("document length fits u32");
        // prefix[i] = bytes before token i; the end-of-text token adds none.
        let mut prefix = Vec::with_capacity(self.with_eos.len() + 1);
        let mut bytes = 0_u64;
        prefix.push(0);
        for &token in tokens {
            bytes += u64::from(token_bytes.get(token as usize).copied().unwrap_or(0));
            prefix.push(bytes);
        }
        prefix.push(bytes);
        if bytes != text_bytes {
            return Err(document_error(
                doc_id,
                DocumentProblem::Bytes {
                    text: text_bytes,
                    tokens: bytes,
                },
            ));
        }
        let mut expect = 0_u32;
        for &i in &spans {
            let span = &self.spans[i as usize];
            if span.doc_offset > expect {
                return Err(document_error(
                    doc_id,
                    DocumentProblem::Uncovered { token: expect },
                ));
            }
            let Some(end) = span
                .doc_offset
                .checked_add(span.length)
                .filter(|&end| span.doc_offset >= expect && end <= total)
            else {
                return Err(document_error(
                    doc_id,
                    DocumentProblem::CoveredTwice {
                        token: span.doc_offset.max(expect.min(total)),
                    },
                ));
            };
            let slice = &self.with_eos[span.doc_offset as usize..end as usize];
            let hash = hash_tokens(&mut self.scratch, slice);
            if span.hash != Some(hash) {
                return Err(ConservationError::Token {
                    sequence_id: span.sequence_id,
                    offset: span.seq_offset,
                    problem: if span.hash.is_none() {
                        TokenProblem::MissingSequence
                    } else {
                        TokenProblem::Mismatch {
                            doc_id: doc_id.to_owned(),
                        }
                    },
                });
            }
            let span = &mut self.spans[i as usize];
            span.byte_start = prefix[span.doc_offset as usize];
            span.byte_end = prefix[end as usize];
            span.eos = end == total;
            expect = end;
        }
        if expect < total {
            return Err(document_error(
                doc_id,
                DocumentProblem::Uncovered { token: expect },
            ));
        }
        self.docs[ordinal as usize].tokens = Some(total - 1);
        Ok(())
    }

    /// Every tokenized document's tokens were seen, and every span's sequence.
    pub(crate) fn finish(&self) -> Conserved {
        if let Some(doc) = self
            .docs
            .iter()
            .find(|doc| doc.input.is_some() && doc.tokens.is_none())
        {
            return Err(document_error(&doc.doc_id, DocumentProblem::NotTokenized));
        }
        if let Some(span) = self.spans.iter().find(|span| span.hash.is_none()) {
            return Err(ConservationError::Token {
                sequence_id: span.sequence_id,
                offset: span.seq_offset,
                problem: TokenProblem::MissingSequence,
            });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The chain: manifests and digests.
// ---------------------------------------------------------------------------

/// Operations that read documents and write a decision per document.
const DOCUMENT_STAGES: [&str; 7] = [
    "exact",
    "bloom",
    "url",
    "minhash",
    "lines",
    "quality",
    "decontaminate",
];

/// One run of a chain.
#[derive(Clone, Debug)]
pub(crate) struct ChainRun {
    pub(crate) path: PathBuf,
    pub(crate) operation: String,
    pub(crate) manifest: Value,
}

impl ChainRun {
    fn open(path: &Path) -> std::result::Result<Self, LineageError> {
        let handle = |error: std::io::Error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                return ChainError::MissingManifest {
                    run: path.to_owned(),
                }
                .into();
            }
            LineageError::Run(
                anyhow::Error::new(error).context(format!("open run {}", path.display())),
            )
        };
        let path = path.canonicalize().map_err(handle)?;
        let manifest_path = path.join("manifest.json");
        let bytes = fs::read(&manifest_path).map_err(handle)?;
        let manifest: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("parse {}", manifest_path.display()))
            .map_err(LineageError::Run)?;
        let operation = match manifest.get("operation").and_then(Value::as_str) {
            Some(operation) => operation.to_owned(),
            None if manifest.get("sources").is_some() => "ingest".to_owned(),
            None => "unknown".to_owned(),
        };
        Ok(Self {
            path,
            operation,
            manifest,
        })
    }

    pub(crate) fn file(&self, key: &str) -> Option<PathBuf> {
        self.manifest
            .get(key)
            .and_then(Value::as_str)
            .map(|name| self.path.join(name))
    }

    fn input(&self) -> Option<PathBuf> {
        self.manifest
            .get("input")
            .and_then(Value::as_str)
            .map(PathBuf::from)
    }

    fn digest(&self, name: &str) -> std::result::Result<String, ChainError> {
        self.manifest
            .get("files")
            .and_then(|files| files.get(name))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| ChainError::Unpinned {
                run: self.path.clone(),
            })
    }
}

/// A chain from `ingest` (first) to `pack` (last), with every link checked.
#[derive(Clone, Debug)]
pub(crate) struct Chain {
    pub(crate) runs: Vec<ChainRun>,
}

impl Chain {
    /// Follow `input` links from `pack` back to `ingest`. Reads manifests only.
    pub(crate) fn open(pack: &Path) -> std::result::Result<Self, LineageError> {
        let mut runs = vec![ChainRun::open(pack)?];
        let mut visited = HashSet::new();
        loop {
            let run = runs.last().expect("one run");
            if !visited.insert(run.path.clone()) {
                return Err(ChainError::Cycle {
                    run: run.path.clone(),
                }
                .into());
            }
            let position = runs.len() - 1;
            let expected = match position {
                0 => "pack",
                1 => "tokenize",
                _ => "a document stage or ingest",
            };
            let ok = match position {
                0 => run.operation == "pack",
                1 => run.operation == "tokenize",
                _ => run.operation == "ingest" || DOCUMENT_STAGES.contains(&run.operation.as_str()),
            };
            if !ok {
                return Err(ChainError::Unsupported {
                    run: run.path.clone(),
                    operation: run.operation.clone(),
                    expected,
                }
                .into());
            }
            if run.operation == "ingest" {
                break;
            }
            let input = run.input().ok_or_else(|| ChainError::MissingManifest {
                run: run.path.clone(),
            })?;
            runs.push(ChainRun::open(&input)?);
        }
        if runs.len() < 3 {
            let run = runs.last().expect("one run");
            return Err(ChainError::Unsupported {
                run: run.path.clone(),
                operation: run.operation.clone(),
                expected: "tokenize",
            }
            .into());
        }
        runs.reverse();
        Ok(Self { runs })
    }

    /// Every file lineage reads, with the digest the chain recorded for it:
    /// each stage's input file against the reader's `input_sha256`, and the
    /// rest against their own run's `files`.
    fn pinned_files(&self) -> std::result::Result<Vec<(PathBuf, String, String)>, ChainError> {
        let mut files = Vec::new();
        for pair in self.runs.windows(2) {
            let [input, reader] = pair else {
                unreachable!()
            };
            let unpinned = || ChainError::Unpinned {
                run: reader.path.clone(),
            };
            let name = reader
                .manifest
                .get("input_file")
                .and_then(Value::as_str)
                .ok_or_else(unpinned)?;
            let sha256 = reader
                .manifest
                .get("input_sha256")
                .and_then(Value::as_str)
                .ok_or_else(unpinned)?;
            let key = if reader.operation == "pack" {
                "tokens"
            } else {
                "documents"
            };
            if input.manifest.get(key).and_then(Value::as_str) != Some(name) {
                return Err(unpinned());
            }
            let produced = input.digest(name)?;
            if produced != sha256 {
                return Err(ChainError::DigestMismatch {
                    run: input.path.clone(),
                    file: name.to_owned(),
                    expected: produced,
                    actual: sha256.to_owned(),
                });
            }
            files.push((input.path.clone(), name.to_owned(), produced));
        }
        for run in &self.runs {
            let keys: &[&str] = match run.operation.as_str() {
                "pack" => &["spans", "sequences", "tokenizer"],
                "ingest" | "tokenize" => &[],
                _ => &["decisions"],
            };
            for key in keys {
                let name = run
                    .manifest
                    .get(key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| ChainError::Unpinned {
                        run: run.path.clone(),
                    })?;
                files.push((run.path.clone(), name.to_owned(), run.digest(name)?));
            }
        }
        Ok(files)
    }

    /// Hash every pinned file; the first mismatch in chain order is the error.
    pub(crate) fn verify(
        &self,
    ) -> std::result::Result<std::result::Result<u64, ChainError>, anyhow::Error> {
        let files = match self.pinned_files() {
            Ok(files) => files,
            Err(error) => return Ok(Err(error)),
        };
        let results = files
            .par_iter()
            .map(|(run, name, _)| {
                let path = run.join(name);
                let bytes = fs::metadata(&path)
                    .with_context(|| format!("stat {}", path.display()))?
                    .len();
                Ok((sha256_file(&path)?, bytes))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut total = 0;
        for ((run, name, expected), (actual, bytes)) in files.iter().zip(results) {
            if &actual != expected {
                return Ok(Err(ChainError::DigestMismatch {
                    run: run.clone(),
                    file: name.clone(),
                    expected: expected.clone(),
                    actual,
                }));
            }
            total += bytes;
        }
        Ok(Ok(total))
    }

    pub(crate) fn ingest(&self) -> &ChainRun {
        &self.runs[0]
    }

    pub(crate) fn tokenize(&self) -> &ChainRun {
        &self.runs[self.runs.len() - 2]
    }

    pub(crate) fn pack(&self) -> &ChainRun {
        &self.runs[self.runs.len() - 1]
    }

    /// The run whose documents `tokenize` read.
    pub(crate) fn tokenize_input(&self) -> &ChainRun {
        &self.runs[self.runs.len() - 3]
    }

    pub(crate) fn document_stages(&self) -> &[ChainRun] {
        &self.runs[1..self.runs.len() - 2]
    }
}

/// Bytes of each BPE token. The GPT-2 byte alphabet maps visible bytes to
/// themselves and assigns the remaining bytes consecutive characters from U+0100.
/// Special tokens are absent: the packer adds EOS separately.
fn token_bytes(tokenizer: &Value) -> std::result::Result<Vec<Vec<u8>>, String> {
    if !tokenizer.get("normalizer").is_none_or(Value::is_null) {
        return Err("has a normalizer; byte offsets need the text as encoded".to_owned());
    }
    let decoder = tokenizer
        .get("decoder")
        .and_then(|d| d.get("type"))
        .and_then(Value::as_str);
    if decoder != Some("ByteLevel") {
        return Err(format!("decoder is {decoder:?}, not ByteLevel"));
    }
    let model = &tokenizer["model"];
    if model["type"] != "BPE" {
        return Err("model is not BPE".to_owned());
    }
    let vocab = model
        .get("vocab")
        .and_then(Value::as_object)
        .ok_or("no model.vocab")?;
    let mut alphabet = [None; 324];
    let mut extension = 256;
    for byte in u8::MIN..=u8::MAX {
        let slot = match byte {
            b'!'..=b'~' | 0xa1..=0xac | 0xae..=0xff => usize::from(byte),
            _ => {
                let slot = extension;
                extension += 1;
                slot
            }
        };
        alphabet[slot] = Some(byte);
    }
    let limit = 1 << 20;
    let mut entries = Vec::new();
    for (token, id) in vocab {
        let id = id.as_u64().ok_or("a vocabulary ID is not an integer")? as usize;
        if id >= limit {
            return Err(format!(
                "vocabulary ID {id} exceeds the {limit}-entry lookup table limit"
            ));
        }
        let bytes = token
            .chars()
            .map(|c| alphabet.get(c as usize).copied().flatten())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("vocabulary entry {token:?} is not byte-level"))?;
        if entries.len() <= id {
            entries.resize_with(id + 1, Vec::new);
        }
        entries[id] = bytes;
    }
    for added in tokenizer
        .get("added_tokens")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(id) = added.get("id").and_then(Value::as_u64)
            && let Some(entry) = entries.get_mut(id as usize)
            && added.get("special").and_then(Value::as_bool) == Some(true)
        {
            entry.clear();
        }
    }
    Ok(entries)
}

// ---------------------------------------------------------------------------
// The I/O shell.
// ---------------------------------------------------------------------------

fn open_reader(
    path: &Path,
    columns: &[&str],
    batch_rows: NonZeroUsize,
) -> Result<(ParquetRecordBatchReader, u64)> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(file)
        .with_context(|| format!("read Parquet metadata from {}", path.display()))?;
    let rows = u64::try_from(builder.metadata().file_metadata().num_rows())?;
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
    let reader = builder
        .with_projection(mask)
        .with_batch_size(batch_rows.get())
        .build()
        .with_context(|| format!("build reader for {}", path.display()))?;
    Ok((reader, rows))
}

fn column<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a ArrayRef> {
    batch
        .column_by_name(name)
        .with_context(|| format!("missing column {name:?}"))
}

fn strings<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a arrow_array::StringArray> {
    column(batch, name)?
        .as_string_opt::<i32>()
        .with_context(|| format!("column {name:?} is not UTF-8"))
}

fn u32s<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a arrow_array::UInt32Array> {
    column(batch, name)?
        .as_primitive_opt::<UInt32Type>()
        .with_context(|| format!("column {name:?} is not u32"))
}

fn u64s<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a arrow_array::UInt64Array> {
    column(batch, name)?
        .as_primitive_opt::<UInt64Type>()
        .with_context(|| format!("column {name:?} is not u64"))
}

/// Ingest-side facts about one document, kept for the lineage row.
#[derive(Default)]
struct Source {
    source_file: Option<u32>,
    source_row: u64,
    record_id: Option<String>,
    url: Option<String>,
    record_offset: Option<u64>,
    record_length: Option<u64>,
    text_exact: Option<bool>,
}

/// Build a lineage run for the chain ending at `pack_run`, under
/// `destination`.
///
/// # Errors
///
/// [`LineageError::BatchRows`] for a read batch above the supported limit;
/// [`LineageError::Chain`] when a link is missing, unpinned or changed;
/// [`LineageError::Conservation`] when a document or token does not end in
/// exactly one state; [`LineageError::Run`] for I/O. Each leaves a directory
/// with no manifest; retrying writes a fresh run.
pub fn lineage(
    pack_run: &Path,
    destination: &Path,
    options: LineageOptions,
    mut on_progress: impl FnMut(LineageProgress),
) -> std::result::Result<(PathBuf, LineageStats), LineageError> {
    let start = Instant::now();
    if options.batch_rows.get() > crate::ingest::MAX_BATCH_ROWS {
        return Err(LineageError::BatchRows(options.batch_rows.get()));
    }
    let chain = Chain::open(pack_run)?;
    on_progress(LineageProgress {
        phase: LineagePhase::Verify,
        done: 0,
        total: 0,
    });
    let verified_bytes = chain.verify().map_err(LineageError::Run)??;
    let verify_seconds = start.elapsed().as_secs_f64();
    let mut output = RunOutput::create_in(destination).map_err(LineageError::Run)?;
    let result = build(&chain, options, &mut output, start, &mut on_progress);
    let mut stats = match result {
        Ok(stats) => stats,
        Err(error) => {
            let message = match &error {
                LineageError::Run(error) => format!("{error:#}"),
                other => other.to_string(),
            };
            let _ = output.event::<()>(STAGE, start, Event::Failed { message });
            return Err(error);
        }
    };
    stats.verified_bytes = verified_bytes;
    stats.verify_seconds = verify_seconds;
    stats.elapsed_seconds = start.elapsed().as_secs_f64();
    let path = output.path().to_owned();
    let manifest = Manifest {
        schema_version: 1,
        operation: STAGE,
        input: &chain.pack().path,
        lineage: LINEAGE,
        spans: SPANS,
        rows: stats.documents,
        chain: chain
            .runs
            .iter()
            .map(|run| ChainEntry {
                operation: &run.operation,
                path: &run.path,
            })
            .collect(),
        options: &options,
    };
    output
        .publish(&stats, &manifest)
        .map_err(LineageError::Run)?;
    Ok((path, stats))
}

#[derive(Serialize)]
struct ChainEntry<'a> {
    operation: &'a str,
    path: &'a Path,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    lineage: &'static str,
    spans: &'static str,
    rows: u64,
    chain: Vec<ChainEntry<'a>>,
    options: &'a LineageOptions,
}

fn build(
    chain: &Chain,
    options: LineageOptions,
    output: &mut RunOutput,
    start: Instant,
    on_progress: &mut impl FnMut(LineageProgress),
) -> std::result::Result<LineageStats, LineageError> {
    let run = |error: anyhow::Error| LineageError::Run(error);
    let build_start = Instant::now();
    let phase = |phase, done, total| LineageProgress { phase, done, total };
    output
        .event(
            STAGE,
            start,
            Event::Started(phase(LineagePhase::Verify, 0, 0)),
        )
        .map_err(run)?;
    let mut report = |output: &mut RunOutput, progress: LineageProgress, previous: u64| {
        on_progress(progress);
        let interval = crate::ingest::PROGRESS_ROWS;
        if progress.done == progress.total || progress.done / interval != previous / interval {
            output.event(STAGE, start, Event::Progress(progress))?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let batch = options.batch_rows;

    // Ingest: every document, and where it came from.
    let ingest = chain.ingest();
    let sources: Vec<String> = ingest
        .manifest
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("sha256").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let documents = ingest
        .file("documents")
        .context("ingest names no documents")
        .map_err(run)?;
    let wet = {
        let file = File::open(&documents).map_err(|e| run(e.into()))?;
        ParquetRecordBatchReaderBuilder::try_new(file)
            .map_err(|e| run(e.into()))?
            .schema()
            .index_of("record_offset")
            .is_ok()
    };
    let mut columns = vec!["doc_id", "source_row", "id", "url"];
    if wet {
        columns.extend(["record_offset", "record_length"]);
    }
    let text_exact = {
        let file = File::open(&documents).map_err(|e| run(e.into()))?;
        ParquetRecordBatchReaderBuilder::try_new(file)
            .map_err(|e| run(e.into()))?
            .schema()
            .index_of("text_exact")
            .is_ok()
    };
    if text_exact {
        columns.push("text_exact");
    }
    let (reader, ingested) = open_reader(&documents, &columns, batch).map_err(run)?;
    let mut ids = Vec::with_capacity(ingested as usize);
    let mut facts = Vec::with_capacity(ingested as usize);
    for batch in reader {
        let batch = batch.map_err(|e| run(e.into()))?;
        let doc_ids = strings(&batch, "doc_id").map_err(run)?;
        let rows = u64s(&batch, "source_row").map_err(run)?;
        let records = strings(&batch, "id").map_err(run)?;
        let urls = strings(&batch, "url").map_err(run)?;
        let offsets = wet
            .then(|| u64s(&batch, "record_offset"))
            .transpose()
            .map_err(run)?;
        let lengths = wet
            .then(|| u64s(&batch, "record_length"))
            .transpose()
            .map_err(run)?;
        let exact = text_exact
            .then(|| column(&batch, "text_exact").map(|c| c.as_boolean().clone()))
            .transpose()
            .map_err(run)?;
        for i in 0..batch.num_rows() {
            let doc_id = doc_ids.value(i);
            let source_file = doc_id
                .strip_prefix("sha256:")
                .and_then(|rest| rest.split(':').next())
                .and_then(|sha| sources.iter().position(|s| s == sha))
                .map(|i| i as u32);
            ids.push(doc_id.to_owned());
            facts.push(Source {
                source_file,
                source_row: rows.value(i),
                record_id: records.is_valid(i).then(|| records.value(i).to_owned()),
                url: urls.is_valid(i).then(|| urls.value(i).to_owned()),
                record_offset: offsets.filter(|o| o.is_valid(i)).map(|o| o.value(i)),
                record_length: lengths.filter(|l| l.is_valid(i)).map(|l| l.value(i)),
                text_exact: exact.as_ref().filter(|e| e.is_valid(i)).map(|e| e.value(i)),
            });
        }
    }
    let mut ledger = Ledger::new(ids)?;

    // Document stages.
    for stage in chain.document_stages() {
        let id = ledger.stage(&stage.operation, stage.operation == "lines");
        let decisions = stage
            .file("decisions")
            .context("stage names no decisions")
            .map_err(run)?;
        let (reader, _) = open_reader(
            &decisions,
            &["doc_id", "kept", "reason", "representative_doc_id"],
            batch,
        )
        .map_err(run)?;
        for batch in reader {
            let batch = batch.map_err(|e| run(e.into()))?;
            let doc_ids = strings(&batch, "doc_id").map_err(run)?;
            let kept = column(&batch, "kept").map_err(run)?.as_boolean();
            let reasons = strings(&batch, "reason").map_err(run)?;
            let reps = strings(&batch, "representative_doc_id").map_err(run)?;
            for i in 0..batch.num_rows() {
                ledger.decide(
                    id,
                    doc_ids.value(i),
                    kept.value(i),
                    reasons.is_valid(i).then(|| reasons.value(i)),
                    reps.is_valid(i).then(|| reps.value(i)),
                )?;
            }
        }
        ledger.close_stage(id)?;
    }

    // What tokenize read: row and text length of each survivor.
    let input = chain.tokenize_input();
    let documents = input
        .file("documents")
        .context("no documents")
        .map_err(run)?;
    let (reader, rows) = open_reader(&documents, &["doc_id", "text"], batch).map_err(run)?;
    let mut row = 0_u64;
    let mut text_hashes = Vec::with_capacity(rows as usize);
    for batch in reader {
        let batch = batch.map_err(|e| run(e.into()))?;
        let doc_ids = strings(&batch, "doc_id").map_err(run)?;
        let text = strings(&batch, "text").map_err(run)?;
        for i in 0..batch.num_rows() {
            let bytes = text.value(i).as_bytes();
            text_hashes.push(xxh3_64(bytes));
            ledger.tokenize_input(row, doc_ids.value(i), bytes.len() as u64)?;
            row += 1;
        }
        report(
            output,
            phase(LineagePhase::Decisions, row, rows),
            row - batch.num_rows() as u64,
        )
        .map_err(run)?;
    }
    ledger.close_tokenize_input()?;

    // Spans, then sequences.
    let pack = chain.pack();
    let spans_path = pack
        .file("spans")
        .context("pack names no spans")
        .map_err(run)?;
    let (reader, _) = open_reader(
        &spans_path,
        &[
            "sequence_id",
            "doc_id",
            "doc_offset",
            "seq_offset",
            "length",
        ],
        NonZeroUsize::new(4_096).unwrap(),
    )
    .map_err(run)?;
    for batch in reader {
        let batch = batch.map_err(|e| run(e.into()))?;
        let sequence = u64s(&batch, "sequence_id").map_err(run)?;
        let doc_ids = strings(&batch, "doc_id").map_err(run)?;
        let doc_offset = u32s(&batch, "doc_offset").map_err(run)?;
        let seq_offset = u32s(&batch, "seq_offset").map_err(run)?;
        let length = u32s(&batch, "length").map_err(run)?;
        for i in 0..batch.num_rows() {
            ledger.span(
                sequence.value(i),
                doc_ids.value(i),
                doc_offset.value(i),
                seq_offset.value(i),
                length.value(i),
            )?;
        }
    }
    let sequences_path = pack
        .file("sequences")
        .context("pack names no sequences")
        .map_err(run)?;
    let (reader, sequences) = open_reader(
        &sequences_path,
        &["sequence_id", "tokens", "valid_tokens"],
        NonZeroUsize::new(64).unwrap(),
    )
    .map_err(run)?;
    let mut done = 0;
    let mut valid_total = 0_u64;
    for batch in reader {
        let batch = batch.map_err(|e| run(e.into()))?;
        let ids = u64s(&batch, "sequence_id").map_err(run)?;
        let valid = u32s(&batch, "valid_tokens").map_err(run)?;
        let tokens = column(&batch, "tokens").map_err(run)?.as_list::<i32>();
        for i in 0..batch.num_rows() {
            let list = tokens.value(i);
            let list = list.as_primitive::<UInt32Type>();
            let n = valid.value(i) as usize;
            if n > list.len() {
                return Err(run(anyhow::anyhow!(
                    "sequence {} has more valid tokens than tokens",
                    ids.value(i)
                )));
            }
            ledger.sequence(ids.value(i), &list.values()[..n])?;
            valid_total += n as u64;
        }
        done += batch.num_rows() as u64;
        report(
            output,
            phase(LineagePhase::Sequences, done, sequences),
            done - batch.num_rows() as u64,
        )
        .map_err(run)?;
    }

    // Tokens, against the spans.
    let tokenizer_path = pack
        .file("tokenizer")
        .context("pack names no tokenizer")
        .map_err(run)?;
    let tokenizer: Value = serde_json::from_slice(
        &fs::read(&tokenizer_path)
            .with_context(|| format!("read {}", tokenizer_path.display()))
            .map_err(run)?,
    )
    .with_context(|| format!("parse {}", tokenizer_path.display()))
    .map_err(run)?;
    let token_bytes = token_bytes(&tokenizer).map_err(|reason| {
        LineageError::Chain(ChainError::Tokenizer {
            run: pack.path.clone(),
            reason,
        })
    })?;
    let token_lengths: Vec<_> = token_bytes.iter().map(|token| token.len() as u32).collect();
    let eos = pack
        .manifest
        .get("eos_id")
        .and_then(Value::as_u64)
        .context("pack manifest has no eos_id")
        .map_err(run)? as u32;
    let tokens_path = chain
        .tokenize()
        .file("tokens")
        .context("tokenize names no tokens")
        .map_err(run)?;
    let (reader, rows) = open_reader(&tokens_path, &["doc_id", "tokens"], batch).map_err(run)?;
    let mut done = 0;
    let mut decoded = Vec::new();
    for batch in reader {
        let batch = batch.map_err(|e| run(e.into()))?;
        let doc_ids = strings(&batch, "doc_id").map_err(run)?;
        let tokens = column(&batch, "tokens").map_err(run)?.as_list::<i32>();
        let values = tokens.values().as_primitive::<UInt32Type>().values();
        let offsets = tokens.value_offsets();
        for i in 0..batch.num_rows() {
            let slice = &values[offsets[i] as usize..offsets[i + 1] as usize];
            let doc_id = doc_ids.value(i);
            ledger.document(doc_id, slice, eos, &token_lengths)?;
            let doc = &ledger.docs[ledger.find(doc_id, "tokenize")? as usize];
            let (input_row, _) = doc.input.expect("a checked document has an input row");
            let mismatch = || document_error(doc_id, DocumentProblem::TextMismatch);
            decoded.clear();
            for &id in slice {
                let bytes = token_bytes
                    .get(id as usize)
                    .filter(|bytes| !bytes.is_empty())
                    .ok_or_else(mismatch)?;
                decoded.extend_from_slice(bytes);
            }
            if xxh3_64(&decoded) != text_hashes[input_row as usize] {
                return Err(mismatch().into());
            }
        }
        done += batch.num_rows() as u64;
        report(
            output,
            phase(LineagePhase::Tokens, done, rows),
            done - batch.num_rows() as u64,
        )
        .map_err(run)?;
    }
    ledger.finish()?;
    let build_seconds = build_start.elapsed().as_secs_f64();

    // Write.
    let write_start = Instant::now();
    let total = ledger.docs.len() as u64;
    report(output, phase(LineagePhase::Write, 0, total), 0).map_err(run)?;
    let lineage_bytes = write_lineage(output, &ledger, &facts).map_err(run)?;
    let spans_bytes = write_spans(output, &ledger).map_err(run)?;
    let mut stats = LineageStats {
        chain: chain.runs.iter().map(|r| r.operation.clone()).collect(),
        documents: ledger.docs.len() as u64,
        sequences,
        spans: ledger.spans.len() as u64,
        tokens: valid_total,
        build_seconds,
        write_seconds: write_start.elapsed().as_secs_f64(),
        lineage_bytes,
        spans_bytes,
        ..LineageStats::default()
    };
    for (doc, fact) in ledger.docs.iter().zip(&facts) {
        match doc.end {
            End::Alive => {
                stats.packed += 1;
                stats.edited += u64::from(doc.edited);
                stats.inexact += u64::from(doc.edited || fact.text_exact != Some(true));
            }
            End::Dropped(stage) => {
                *stats
                    .dropped
                    .entry(ledger.stages[usize::from(stage)].0.clone())
                    .or_default() += 1;
            }
        }
    }
    output
        .event(
            STAGE,
            start,
            Event::Finished(phase(LineagePhase::Write, total, total)),
        )
        .map_err(run)?;
    Ok(stats)
}

fn lookup_properties(rows: u64) -> impl FnOnce(WriterPropertiesBuilder) -> WriterPropertiesBuilder {
    move |builder| {
        let doc_id = ColumnPath::from("doc_id");
        builder
            .set_data_page_row_count_limit(PAGE_ROWS)
            .set_write_batch_size(PAGE_ROWS)
            .set_max_row_group_row_count(Some(GROUP_ROWS))
            .set_column_bloom_filter_enabled(doc_id.clone(), true)
            .set_column_bloom_filter_fpp(doc_id.clone(), BLOOM_FPP)
            .set_column_bloom_filter_max_ndv(doc_id, rows.min(GROUP_ROWS as u64).max(1))
    }
}

pub(crate) fn lineage_schema() -> SchemaRef {
    let decision = Fields::from(vec![
        Field::new("stage", DataType::Utf8, false),
        Field::new("run", DataType::UInt16, false),
        Field::new("kept", DataType::Boolean, false),
        Field::new("reason", DataType::Utf8, true),
        Field::new("representative_doc_id", DataType::Utf8, true),
    ]);
    Arc::new(Schema::new(vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("source_file", DataType::UInt32, true),
        Field::new("source_row", DataType::UInt64, false),
        Field::new("record_id", DataType::Utf8, true),
        Field::new("url", DataType::Utf8, true),
        Field::new("record_offset", DataType::UInt64, true),
        Field::new("record_length", DataType::UInt64, true),
        Field::new("text_bytes", DataType::UInt64, true),
        Field::new("text_exact", DataType::Boolean, true),
        Field::new(
            "end_state",
            DataType::Dictionary(Box::new(DataType::Int8), Box::new(DataType::Utf8)),
            false,
        ),
        Field::new("end_stage", DataType::Utf8, true),
        Field::new(
            "decisions",
            DataType::List(Arc::new(Field::new(
                "item",
                DataType::Struct(decision),
                true,
            ))),
            false,
        ),
        Field::new("input_row", DataType::UInt64, true),
        Field::new("tokens", DataType::UInt32, true),
        Field::new(
            "sequences",
            DataType::List(Arc::new(Field::new("item", DataType::UInt64, true))),
            true,
        ),
    ]))
}

fn write_lineage(output: &RunOutput, ledger: &Ledger, facts: &[Source]) -> Result<u64> {
    let schema = lineage_schema();
    let mut order: Vec<u32> = (0..ledger.docs.len() as u32).collect();
    order.par_sort_unstable_by(|&a, &b| {
        ledger.docs[a as usize]
            .doc_id
            .cmp(&ledger.docs[b as usize].doc_id)
    });
    let mut writer = output.writer_with(
        LINEAGE,
        schema.clone(),
        lookup_properties(order.len() as u64),
    )?;
    let decision_fields = match schema.field_with_name("decisions")?.data_type() {
        DataType::List(item) => match item.data_type() {
            DataType::Struct(fields) => fields.clone(),
            _ => unreachable!(),
        },
        _ => unreachable!(),
    };
    for chunk in order.chunks(PAGE_ROWS * 8) {
        let mut doc_id = StringBuilder::new();
        let mut source_file = UInt32Builder::new();
        let mut source_row = UInt64Builder::new();
        let mut record_id = StringBuilder::new();
        let mut url = StringBuilder::new();
        let mut record_offset = UInt64Builder::new();
        let mut record_length = UInt64Builder::new();
        let mut text_bytes = UInt64Builder::new();
        let mut text_exact = BooleanBuilder::new();
        let mut end_state = StringDictionaryBuilder::<Int8Type>::new();
        let mut end_stage = StringBuilder::new();
        let mut decisions =
            ListBuilder::new(StructBuilder::from_fields(decision_fields.clone(), 0));
        let mut input_row = UInt64Builder::new();
        let mut tokens = UInt32Builder::new();
        let mut sequences = ListBuilder::new(UInt64Builder::new());
        for &ordinal in chunk {
            let doc = &ledger.docs[ordinal as usize];
            let fact = &facts[ordinal as usize];
            doc_id.append_value(&doc.doc_id);
            source_file.append_option(fact.source_file);
            source_row.append_value(fact.source_row);
            record_id.append_option(fact.record_id.as_deref());
            url.append_option(fact.url.as_deref());
            record_offset.append_option(fact.record_offset);
            record_length.append_option(fact.record_length);
            text_bytes.append_option(doc.input.map(|(_, bytes)| bytes));
            text_exact.append_option(fact.text_exact.map(|exact| exact && !doc.edited));
            match doc.end {
                End::Alive => {
                    end_state.append_value("packed");
                    end_stage.append_null();
                }
                End::Dropped(stage) => {
                    end_state.append_value("dropped");
                    end_stage.append_value(&ledger.stages[usize::from(stage)].0);
                }
            }
            let items = decisions.values();
            for decision in &doc.decisions {
                items
                    .field_builder::<StringBuilder>(0)
                    .unwrap()
                    .append_value(&ledger.stages[usize::from(decision.stage)].0);
                items
                    .field_builder::<UInt16Builder>(1)
                    .unwrap()
                    .append_value(decision.stage + 1);
                items
                    .field_builder::<BooleanBuilder>(2)
                    .unwrap()
                    .append_value(decision.kept);
                items
                    .field_builder::<StringBuilder>(3)
                    .unwrap()
                    .append_option(decision.reason.as_deref());
                items
                    .field_builder::<StringBuilder>(4)
                    .unwrap()
                    .append_option(decision.representative.as_deref());
                items.append(true);
            }
            decisions.append(true);
            input_row.append_option(doc.input.map(|(row, _)| row));
            tokens.append_option(doc.tokens);
            if doc.tokens.is_some() {
                let mut ids: Vec<u64> = doc
                    .spans
                    .iter()
                    .map(|&i| ledger.spans[i as usize].sequence_id)
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                sequences.values().append_slice(&ids);
                sequences.append(true);
            } else {
                sequences.append_null();
            }
        }
        let columns: Vec<ArrayRef> = vec![
            Arc::new(doc_id.finish()),
            Arc::new(source_file.finish()),
            Arc::new(source_row.finish()),
            Arc::new(record_id.finish()),
            Arc::new(url.finish()),
            Arc::new(record_offset.finish()),
            Arc::new(record_length.finish()),
            Arc::new(text_bytes.finish()),
            Arc::new(text_exact.finish()),
            Arc::new(end_state.finish()),
            Arc::new(end_stage.finish()),
            Arc::new(decisions.finish()),
            Arc::new(input_row.finish()),
            Arc::new(tokens.finish()),
            Arc::new(sequences.finish()),
        ];
        writer.write(&RecordBatch::try_new(schema.clone(), columns)?)?;
    }
    finish_parquet(writer, LINEAGE)
}

pub(crate) fn spans_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("sequence_id", DataType::UInt64, false),
        Field::new("seq_offset", DataType::UInt32, false),
        Field::new("length", DataType::UInt32, false),
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("doc_offset", DataType::UInt32, false),
        Field::new("byte_start", DataType::UInt64, false),
        Field::new("byte_end", DataType::UInt64, false),
        Field::new("eos", DataType::Boolean, false),
    ]))
}

fn write_spans(output: &RunOutput, ledger: &Ledger) -> Result<u64> {
    let schema = spans_schema();
    let mut writer = output.writer_with(SPANS, schema.clone(), |builder| {
        builder
            .set_data_page_row_count_limit(PAGE_ROWS)
            .set_write_batch_size(PAGE_ROWS)
            .set_max_row_group_row_count(Some(GROUP_ROWS))
    })?;
    for chunk in ledger.spans.chunks(PAGE_ROWS * 8) {
        let mut doc_id = StringBuilder::new();
        for span in chunk {
            doc_id.append_value(&ledger.docs[span.doc as usize].doc_id);
        }
        let columns: Vec<ArrayRef> = vec![
            Arc::new(arrow_array::UInt64Array::from_iter_values(
                chunk.iter().map(|s| s.sequence_id),
            )),
            Arc::new(arrow_array::UInt32Array::from_iter_values(
                chunk.iter().map(|s| s.seq_offset),
            )),
            Arc::new(arrow_array::UInt32Array::from_iter_values(
                chunk.iter().map(|s| s.length),
            )),
            Arc::new(doc_id.finish()),
            Arc::new(arrow_array::UInt32Array::from_iter_values(
                chunk.iter().map(|s| s.doc_offset),
            )),
            Arc::new(arrow_array::UInt64Array::from_iter_values(
                chunk.iter().map(|s| s.byte_start),
            )),
            Arc::new(arrow_array::UInt64Array::from_iter_values(
                chunk.iter().map(|s| s.byte_end),
            )),
            Arc::new(arrow_array::BooleanArray::from_iter(
                chunk.iter().map(|s| Some(s.eos)),
            )),
        ];
        writer.write(&RecordBatch::try_new(schema.clone(), columns)?)?;
    }
    finish_parquet(writer, SPANS)
}

#[cfg(test)]
mod tests;
