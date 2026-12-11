//! Keep the newest copy of each URL.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder};
use arrow_array::{Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Schema};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_128;

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows};
use crate::output::{DECISIONS, DOCUMENTS};

const STAGE: &str = "dedup";

/// Batch size for a URL dedup run.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct UrlOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
}

impl Default for UrlOptions {
    fn default() -> Self {
        Self {
            batch_rows: NonZeroUsize::new(256).unwrap(),
        }
    }
}

/// Counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct UrlProgress {
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows classified so far.
    pub rows_read: u64,
    /// Rows written.
    pub rows_kept: u64,
    /// Older copies of a URL that was seen again.
    pub rows_dropped: u64,
}

impl Rows for UrlProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// Counts, output sizes and time for a completed URL dedup run.
#[derive(Debug, Deserialize, Serialize)]
pub struct UrlStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: UrlProgress,
    /// Distinct nonempty URLs.
    pub distinct_urls: u64,
    /// Rows with a null or empty URL, all kept.
    pub rows_without_url: u64,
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
    options: UrlOptions,
}

/// The copy of a URL that survives so far.
struct Newest {
    /// Seconds since the Unix epoch; `i64::MIN` when the row has no date.
    date: i64,
    row: u64,
    doc_id: String,
}

/// Keep, for each nonempty `url`, the row with the latest `date`.
///
/// Ties, including rows without a date, go to the earliest row. Rows with a
/// null or empty URL are kept. A run without a `date` column keeps the first
/// copy of each URL. Dates must be RFC 3339 UTC (`2024-12-01T17:20:07Z`), as
/// in FineWeb and Common Crawl, or bare dates (`2024-12-01`). Dropped rows name the kept copy as their
/// representative.
///
/// Memory grows with distinct URLs: about 100 bytes each, including the kept
/// document ID.
///
/// # Errors
///
/// Fails on invalid input, an unparseable date, or I/O. Failed runs do not
/// publish a manifest.
pub fn url_dedup(
    input: &Path,
    destination: &Path,
    options: UrlOptions,
    mut on_progress: impl FnMut(UrlProgress),
) -> Result<(PathBuf, UrlStats)> {
    let start = Instant::now();
    let input = DocumentRun::open(input)?;
    // Served from the result cache when this input and options ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "url",
                "1",
                &crate::cache::documents_fingerprint(&input.path)?,
                &crate::cache::canonical_options(&options, &["batch_rows"]),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<UrlStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "url",
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }
    let (reader, schema) = input.reader(options.batch_rows, &["url", "doc_id"])?;
    let dated = match schema.index_of("date") {
        Ok(index) => {
            ensure!(
                schema.field(index).data_type() == &DataType::Utf8,
                "expected UTF-8 column \"date\""
            );
            true
        }
        Err(_) => false,
    };

    // Pass 1: the newest row for each URL.
    let mut newest: HashMap<u128, Newest> = HashMap::new();
    let mut rows_without_url = 0;
    let columns: &[&str] = if dated {
        &["url", "date", "doc_id"]
    } else {
        &["url", "doc_id"]
    };
    let mut row = 0_u64;
    for batch in input.columns(columns, options.batch_rows, 0, input.rows)? {
        let batch = batch.with_context(|| format!("read URLs at row {row}"))?;
        let urls = strings(&batch, "url")?;
        let ids = strings(&batch, "doc_id")?;
        let dates = dated.then(|| strings(&batch, "date")).transpose()?;
        for index in 0..batch.num_rows() {
            let position = row + index as u64;
            ensure!(
                !ids.is_null(index),
                "null doc_id at document row {position}"
            );
            let Some(url) = url_at(urls, index) else {
                rows_without_url += 1;
                continue;
            };
            let date = match dates.and_then(|dates| url_at(dates, index)) {
                Some(date) => timestamp(date)
                    .with_context(|| format!("date {date:?} at document row {position}"))?,
                None => i64::MIN,
            };
            match newest.entry(xxh3_128(url.as_bytes())) {
                Entry::Vacant(entry) => {
                    entry.insert(Newest {
                        date,
                        row: position,
                        doc_id: ids.value(index).to_owned(),
                    });
                }
                Entry::Occupied(mut entry) if date > entry.get().date => {
                    entry.insert(Newest {
                        date,
                        row: position,
                        doc_id: ids.value(index).to_owned(),
                    });
                }
                Entry::Occupied(_) => {}
            }
        }
        row += batch.num_rows() as u64;
    }

    // Pass 2: keep the newest rows.
    let decision_schema = Arc::new(Schema::new(decision_fields([])));
    let mut rows = UrlProgress {
        rows_total: input.rows,
        ..UrlProgress::default()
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
        |batch, rows| {
            let first_row = rows.rows_read;
            let urls = strings(&batch, "url")?;
            let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
            let mut reasons = StringBuilder::new();
            let mut representatives = StringBuilder::new();
            for index in 0..batch.num_rows() {
                let position = first_row + index as u64;
                let winner = url_at(urls, index)
                    .map(|url| {
                        newest.get(&xxh3_128(url.as_bytes())).with_context(|| {
                            format!("URL at row {position} changed between passes")
                        })
                    })
                    .transpose()?
                    .filter(|winner| winner.row != position);
                keep.append_value(winner.is_none());
                reasons.append_option(winner.map(|_| "url_duplicate"));
                representatives.append_option(winner.map(|w| w.doc_id.as_str()));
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
                    Arc::new(representatives.finish()),
                ],
            )?;
            Ok(Classified {
                documents: batch,
                keep,
                decisions,
            })
        },
        &mut on_progress,
    )?;
    let stats = UrlStats {
        rows,
        distinct_urls: newest.len() as u64,
        rows_without_url,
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
            operation: "url",
            input: &input.path,
            documents: DOCUMENTS,
            decisions: DECISIONS,
            rows: rows.rows_kept,
            options,
        },
    )?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "url", &path);
        crate::cache::record(
            root,
            "url",
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}

fn url_at(values: &StringArray, index: usize) -> Option<&str> {
    (!values.is_null(index))
        .then(|| values.value(index))
        .filter(|value| !value.is_empty())
}

/// Seconds since the Unix epoch for an RFC 3339 UTC timestamp, with optional
/// fractional seconds, which are ignored, or for a bare date at midnight.
fn timestamp(value: &str) -> Result<i64> {
    if value.len() == 10 {
        return timestamp(&format!("{value}T00:00:00Z"));
    }
    let bytes = value.as_bytes();
    let digits = |range: std::ops::Range<usize>| -> Result<i64> {
        let part = value.get(range).context("too short")?;
        ensure!(
            part.bytes().all(|b| b.is_ascii_digit()),
            "not a number: {part:?}"
        );
        Ok(part.parse()?)
    };
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        bail!("expected RFC 3339 UTC or a date, such as 2024-12-01T17:20:07Z or 2024-12-01");
    }
    let rest = &value[19..];
    let zone = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    ensure!(
        rest.starts_with(['.', 'Z', '+']) && matches!(zone, "Z" | "+00:00"),
        "expected a UTC time ending in Z"
    );
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let (hour, minute, second) = (digits(11..13)?, digits(14..16)?, digits(17..19)?);
    ensure!(
        (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour < 24
            && minute < 60
            && second <= 60,
        "field out of range"
    );
    // Days from 1970-01-01 to the given civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::timestamp;

    fn check(value: &str, expected: Option<i64>) {
        assert_eq!(timestamp(value).ok(), expected, "{value:?}");
    }

    #[test]
    fn parses_rfc3339_utc() {
        check("1970-01-01T00:00:00Z", Some(0));
        check("2000-03-01T00:00:00Z", Some(951_868_800));
        check("2024-12-01T17:20:07Z", Some(1_733_073_607));
        check("2024-12-01T17:20:07.123Z", Some(1_733_073_607));
        check("2024-12-01T17:20:07+00:00", Some(1_733_073_607));
        check("1969-12-31T23:59:59Z", Some(-1));
        check("2024-12-01 17:20:07Z", None);
        check("2024-12-01T17:20:07+02:00", None);
        check("2024-13-01T00:00:00Z", None);
        check("2024-12-01", Some(1_733_011_200));
        check("2024-12-1", None);
    }
}
