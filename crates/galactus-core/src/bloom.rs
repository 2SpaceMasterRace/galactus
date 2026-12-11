use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder};
use arrow_array::{RecordBatch, StringArray};
use arrow_schema::Schema;
use galactus_kernels::BloomFilter;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_128;

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "dedup";

/// Batch size and memory for a Bloom dedup run.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct BloomOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// Bit-array size. About 11 bits per distinct document gives a 1% false-positive rate.
    pub filter_bytes: NonZeroUsize,
    /// Also keep an exact set of text hashes and count the filter's false positives.
    ///
    /// The set costs memory in proportion to distinct documents, which is the
    /// cost the filter exists to avoid. Use it to size the filter.
    pub audit: bool,
}

impl Default for BloomOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
            filter_bytes: NonZeroUsize::new(64 << 20).unwrap(),
            audit: false,
        }
    }
}

/// Document counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct BloomProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows written.
    pub rows_kept: u64,
    /// Rows the filter reported as already seen.
    pub rows_dropped: u64,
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
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct BloomAudit {
    /// Distinct texts, by 128-bit hash.
    pub distinct_keys: u64,
    /// New texts the filter reported as seen.
    pub false_positives: u64,
    /// `false_positives / distinct_keys`.
    pub measured_false_positive_rate: f64,
}

/// Result and filter state for a completed Bloom dedup run.
#[derive(Debug, Deserialize, Serialize)]
pub struct BloomStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: BloomProgress,
    /// Allocated bit-array bytes.
    pub filter_bytes: usize,
    /// Filter bits per document the filter reported as new.
    pub bits_per_key: f64,
    /// Fraction of filter bits set at the end of the run.
    pub occupancy: f64,
    /// Chance that a new text would report as seen, given the final bits.
    pub estimated_false_positive_rate: f64,
    /// Present when the run was audited.
    pub audit: Option<BloomAudit>,
    /// Bytes in the output documents file.
    pub documents_bytes: u64,
    /// Bytes in the output decisions file.
    pub decisions_bytes: u64,
    /// Time through syncing both Parquet files.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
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

/// Drop documents whose exact text the Bloom filter has probably seen, in input order.
///
/// This is approximate: a false positive drops a document that was new, and
/// no representative ID is recorded. Results depend on input order and are
/// the same on every run over the same input.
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
    let start = Instant::now();
    let mut keys = Keys {
        filter: BloomFilter::new(options.filter_bytes)?,
        audit: options.audit.then(Audit::default),
    };
    let input = DocumentRun::open(input)?;
    // Served from the result cache when this input and options ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "bloom",
                "1",
                &crate::cache::documents_fingerprint(&input.path)?,
                &crate::cache::canonical_options(&options, &["batch_rows"]),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<BloomStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "bloom",
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }
    let (reader, schema) = input.reader(options.batch_rows, &["text", "doc_id"])?;
    let decision_schema = Arc::new(Schema::new(decision_fields([])));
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
        |batch, rows| classify(batch, &mut keys, rows, &decision_schema),
        &mut on_progress,
    )?;
    let stats = BloomStats {
        rows,
        filter_bytes: keys.filter.bytes(),
        bits_per_key: keys.filter.bytes() as f64 * 8.0 / rows.rows_kept.max(1) as f64,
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
        cached: false,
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
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "bloom", &path);
        crate::cache::record(
            root,
            "bloom",
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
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
    fn repeated(&mut self, key: &[u8]) -> Result<bool> {
        let repeated = self.filter.check_and_insert(key);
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

fn classify(
    batch: RecordBatch,
    keys: &mut Keys,
    rows: &mut BloomProgress,
    decision_schema: &Arc<Schema>,
) -> Result<Classified> {
    let first_row = rows.rows_read;
    let ids = strings(&batch, "doc_id")?;
    let text = strings(&batch, "text")?;
    let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
    let mut reasons = StringBuilder::new();
    for row in 0..batch.num_rows() {
        let value = document_text(text, ids, row, first_row + row as u64)?;
        let repeated = keys.repeated(value.as_bytes())?;
        keep.append_value(!repeated);
        reasons.append_option(repeated.then_some("bloom_duplicate"));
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
        ],
    )?;
    Ok(Classified {
        documents: batch,
        keep,
        decisions,
    })
}
