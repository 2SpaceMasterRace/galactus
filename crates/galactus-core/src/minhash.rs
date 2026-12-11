//! Near-duplicate dedup: MinHash LSH candidates, exact Jaccard inside each
//! candidate cluster, smallest document ID kept.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use arrow_array::builder::{BooleanBuilder, StringBuilder, UInt64Builder};
use arrow_array::{Array, Float64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use galactus_kernels::{MinHash, UnionFind, jaccard};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::output::{DECISIONS, DOCUMENTS, finish_parquet};

const STAGE: &str = "dedup";
const PAIRS: &str = "pairs.parquet";
/// Width of one similarity band in `pairs.parquet`.
const SAMPLE_BANDS: usize = 10;
/// Clusters listed in the stats, largest first.
const LARGEST_CLUSTERS: usize = 5;

/// Shingling, banding, verification and resource settings for MinHash dedup.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct MinhashOptions {
    /// Rows requested per decoded batch, from 1 through 4,096.
    pub batch_rows: NonZeroUsize,
    /// Words per shingle.
    pub shingle_words: NonZeroUsize,
    /// LSH bands. Documents sharing any band key become candidates.
    pub bands: NonZeroUsize,
    /// MinHash values per band.
    pub rows: NonZeroUsize,
    /// Exact Jaccard at or above which two candidates are duplicates. 0 trusts the bands.
    pub threshold: f64,
    /// Seeds the hash functions.
    pub seed: u64,
    /// Memory for band rows before they are sorted and spilled to disk.
    pub memory_bytes: NonZeroUsize,
    /// Worker threads. `None` uses every core. Results do not depend on it.
    pub threads: Option<NonZeroUsize>,
    /// Write this many candidate pairs per 0.1-wide similarity band to `pairs.parquet`.
    pub sample_pairs: Option<NonZeroUsize>,
}

impl Default for MinhashOptions {
    fn default() -> Self {
        let n = |v| NonZeroUsize::new(v).unwrap();
        Self {
            batch_rows: n(256),
            shingle_words: n(5),
            bands: n(14),
            rows: n(8),
            // Raw crawl text keeps menus and footers, so one site template
            // alone reaches 0.7–0.9. 0.9 until extraction (R9) runs first.
            threshold: 0.9,
            seed: 1,
            memory_bytes: n(1 << 30),
            threads: None,
            sample_pairs: None,
        }
    }
}

/// The pass a run is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MinhashPhase {
    /// Reading text and computing band keys.
    #[default]
    Signatures,
    /// Comparing candidates by exact Jaccard.
    Verify,
    /// Writing kept documents and decisions.
    Write,
}

/// Counts after each processed batch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct MinhashProgress {
    /// Current pass.
    pub phase: MinhashPhase,
    /// Rows in the input artifact.
    pub rows_total: u64,
    /// Rows done in the current pass.
    pub rows_done: u64,
    /// Rows written.
    pub rows_kept: u64,
    /// Near-duplicates dropped.
    pub rows_dropped: u64,
}

impl Rows for MinhashProgress {
    fn read(&self) -> u64 {
        self.rows_done
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// Two documents and their exact similarity.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MinhashPair {
    /// One document.
    pub doc_id_a: String,
    /// The other.
    pub doc_id_b: String,
    /// Exact Jaccard similarity of their shingle sets.
    pub jaccard: f64,
}

/// One of the largest clusters.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MinhashCluster {
    /// The `cluster_id` in `decisions.parquet`.
    pub cluster_id: u64,
    /// Members, including the kept one.
    pub size: u64,
    /// The kept member: the smallest document ID.
    pub representative_doc_id: String,
    /// The least similar pair of members; absent when shingles were not kept (threshold 0).
    pub least_similar: Option<MinhashPair>,
}

/// Result, work counts and time for a completed MinHash dedup run.
#[derive(Debug, Deserialize, Serialize)]
pub struct MinhashStats {
    /// Final counts.
    #[serde(flatten)]
    pub rows: MinhashProgress,
    /// Documents with fewer words than a shingle: never matched, always kept.
    pub documents_without_shingles: u64,
    /// (band, key, document) rows sorted.
    pub band_rows: u64,
    /// Sorted runs written to disk; 0 when every row fit in memory.
    pub spill_runs: u64,
    /// Bytes written to disk by those runs.
    pub spill_bytes: u64,
    /// Band buckets holding two or more documents.
    pub colliding_buckets: u64,
    /// Documents in the fullest band bucket.
    pub largest_bucket: u64,
    /// Connected groups of documents that share band keys.
    pub candidate_clusters: u64,
    /// Documents in those groups.
    pub candidate_documents: u64,
    /// Distinct shingles held for candidate documents, 4 bytes each.
    pub candidate_shingles: u64,
    /// Exact Jaccard comparisons made.
    pub pairs_compared: u64,
    /// Final near-duplicate clusters.
    pub clusters: u64,
    /// Documents in final clusters, including the kept ones.
    pub clustered_documents: u64,
    /// The largest final clusters.
    pub largest_clusters: Vec<MinhashCluster>,
    /// Time computing signatures and sorting band rows.
    pub signature_seconds: f64,
    /// Time loading shingles and comparing candidates.
    pub verify_seconds: f64,
    /// Bytes in the output documents file.
    pub documents_bytes: u64,
    /// Bytes in the output decisions file.
    pub decisions_bytes: u64,
    /// Time through syncing every output file.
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
    pairs: Option<&'static str>,
    rows: u64,
    options: MinhashOptions,
}

/// Drop near-duplicate documents, keeping the smallest `doc_id` of each cluster.
///
/// 1. Shingle each text (datatrove's normalization, word n-grams), take
///    `bands × rows` MinHash values, and hash each band into a key.
/// 2. Sort (key, band, document) rows within `memory_bytes`, spilling sorted
///    runs to disk past that, and union documents that share a key.
/// 3. Inside each such candidate cluster, compare every pair by exact Jaccard
///    of shingle sets, as Olmo 3 does, and union pairs at or above
///    `threshold`. Identical sets are joined without comparing.
/// 4. Write every document except the non-smallest members of each cluster.
///
/// Documents shorter than one shingle are kept. Output is the same for any
/// thread count, batch size or memory budget.
///
/// Memory: 16 bytes per band row up to `memory_bytes`, plus shingle sets and
/// IDs of candidate documents only, 4 bytes per distinct shingle.
///
/// # Errors
///
/// Fails on invalid input or options, more than `u32::MAX` rows, or I/O.
/// Failed runs do not publish a manifest.
pub fn minhash_dedup(
    input: &Path,
    destination: &Path,
    options: MinhashOptions,
    mut on_progress: impl FnMut(MinhashProgress),
) -> Result<(PathBuf, MinhashStats)> {
    let start = Instant::now();
    ensure!(
        (0.0..=1.0).contains(&options.threshold),
        "threshold must be between 0 and 1"
    );
    let input = DocumentRun::open(input)?;
    // Served from the result cache when this input and options ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| {
            Ok::<_, anyhow::Error>(crate::cache::fingerprint(&[
                "minhash",
                "1",
                &crate::cache::documents_fingerprint(&input.path)?,
                &crate::cache::canonical_options(
                    &options,
                    &["batch_rows", "threads", "memory_bytes"],
                ),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<MinhashStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "minhash",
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
    let documents = u32::try_from(input.rows)
        .with_context(|| format!("{} rows exceed the limit of {}", input.rows, u32::MAX))?;
    let mut builder = rayon::ThreadPoolBuilder::new();
    if let Some(threads) = options.threads {
        builder = builder.num_threads(threads.get());
    }
    let pool = builder.build().context("start worker threads")?;
    let minhash = MinHash::new(
        options.shingle_words,
        options.bands,
        options.rows,
        options.seed,
    );
    let mut progress = MinhashProgress {
        rows_total: input.rows,
        ..MinhashProgress::default()
    };
    on_progress(progress);

    // Pass 1: band keys, sorted and grouped.
    fs::create_dir_all(destination).with_context(|| format!("create {}", destination.display()))?;
    let scratch = tempfile::Builder::new()
        .prefix(".minhash-spill-")
        .tempdir_in(destination)
        .with_context(|| format!("create spill directory under {}", destination.display()))?;
    let mut spill = Spill::new(options.memory_bytes.get(), scratch.path());
    let mut without_shingles = 0;
    for batch in input.columns(&["text"], options.batch_rows, 0, input.rows)? {
        let batch = batch.with_context(|| format!("read text at row {}", progress.rows_done))?;
        let text = strings(&batch, "text")?;
        let first = progress.rows_done;
        let keys: Vec<Option<Vec<u64>>> = pool.install(|| {
            (0..batch.num_rows())
                .into_par_iter()
                .map_init(Shingler::default, |work, row| {
                    ensure!(
                        !text.is_null(row),
                        "null text at document row {}",
                        first + row as u64
                    );
                    Ok(work.band_keys(&minhash, text.value(row)))
                })
                .collect::<Result<_>>()
        })?;
        for (row, keys) in keys.into_iter().enumerate() {
            let document = u32::try_from(first + row as u64)?;
            match keys {
                None => without_shingles += 1,
                Some(keys) => {
                    for (band, key) in keys.into_iter().enumerate() {
                        spill.push(Entry {
                            key,
                            band: u32::try_from(band)?,
                            document,
                        })?;
                    }
                }
            }
        }
        progress.rows_done += batch.num_rows() as u64;
        on_progress(progress);
    }
    ensure!(
        progress.rows_done == input.rows,
        "expected {} rows, read {}",
        input.rows,
        progress.rows_done
    );
    let mut candidates = UnionFind::new(documents as usize);
    let buckets = spill.groups(|group| {
        for entry in &group[1..] {
            candidates.union(group[0].document, entry.document);
        }
    })?;
    let (band_rows, spill_runs, spill_bytes) = (spill.rows, spill.runs.len() as u64, spill.bytes);
    drop(spill);
    // Deleting the spill directory frees its disk before the output is written.
    drop(scratch);
    let signature_seconds = start.elapsed().as_secs_f64();

    // Pass 2: exact Jaccard inside each candidate cluster.
    let verify_start = Instant::now();
    progress.phase = MinhashPhase::Verify;
    progress.rows_done = 0;
    on_progress(progress);
    let mut roots: Vec<u32> = (0..documents).map(|d| candidates.find(d)).collect();
    let mut sizes: HashMap<u32, u32> = HashMap::new();
    for &root in &roots {
        *sizes.entry(root).or_default() += 1;
    }
    // Candidate documents in ascending order; `dense` indexes into it.
    let candidate_docs: Vec<u32> = (0..documents)
        .filter(|&d| sizes[&roots[d as usize]] > 1)
        .collect();
    let candidate_clusters = sizes.values().filter(|&&size| size > 1).count() as u64;
    let need_shingles = options.threshold > 0.0 || options.sample_pairs.is_some();
    let (ids, sets) = load_candidates(
        &input,
        &candidate_docs,
        need_shingles,
        &minhash,
        &pool,
        options.batch_rows,
    )?;
    let candidate_shingles = sets.iter().map(|set| set.len() as u64).sum();
    let mut groups: HashMap<u32, Vec<u32>> = HashMap::new();
    for (dense, &doc) in candidate_docs.iter().enumerate() {
        groups
            .entry(roots[doc as usize])
            .or_default()
            .push(u32::try_from(dense)?);
    }
    roots.clear();
    roots.shrink_to_fit();
    let mut groups: Vec<Vec<u32>> = groups.into_values().collect();
    groups.sort_unstable_by_key(|members| members[0]);
    let compared: Vec<Compared> = pool.install(|| {
        groups
            .par_iter()
            .map(|members| compare(members, &sets, &ids, options))
            .collect()
    });
    let mut clusters = UnionFind::new(candidate_docs.len());
    let mut pairs_compared = 0;
    let mut samples = Vec::new();
    for result in compared {
        pairs_compared += result.pairs_compared;
        for (a, b) in result.edges {
            clusters.union(a, b);
        }
        samples.extend(result.samples);
    }
    if let Some(limit) = options.sample_pairs {
        samples = keep_lowest(samples, limit.get());
    }

    // Number final clusters by smallest member and pick the smallest ID.
    let mut cluster_of = vec![u32::MAX; candidate_docs.len()];
    let mut representative: Vec<u32> = Vec::new();
    let mut members: Vec<u32> = Vec::new();
    let mut slot: HashMap<u32, u32> = HashMap::new();
    for dense in 0..u32::try_from(candidate_docs.len())? {
        let root = clusters.find(dense);
        let id = *slot.entry(root).or_insert_with(|| {
            representative.push(dense);
            members.push(0);
            u32::try_from(representative.len() - 1).expect("fewer clusters than documents")
        });
        cluster_of[dense as usize] = id;
        members[id as usize] += 1;
        if ids[dense as usize] < ids[representative[id as usize] as usize] {
            representative[id as usize] = dense;
        }
    }
    // Singleton clusters are documents whose candidates all fell below threshold.
    let mut numbering = vec![u64::MAX; representative.len()];
    let mut next = 0;
    for &id in &cluster_of {
        let id = id as usize;
        if members[id] > 1 && numbering[id] == u64::MAX {
            numbering[id] = next;
            next += 1;
        }
    }
    let largest_clusters = largest(
        &numbering,
        &members,
        &representative,
        &cluster_of,
        &ids,
        &sets,
        need_shingles,
        &pool,
    );
    let clustered_documents = members
        .iter()
        .filter(|&&m| m > 1)
        .map(|&m| u64::from(m))
        .sum();
    let verify_seconds = verify_start.elapsed().as_secs_f64();

    // Pass 3: write.
    progress.phase = MinhashPhase::Write;
    progress.rows_done = 0;
    let decision_schema = Arc::new(Schema::new(decision_fields([Field::new(
        "cluster_id",
        DataType::UInt64,
        true,
    )])));
    let sampled: Vec<u32> = {
        let mut docs: Vec<u32> = samples
            .iter()
            .flat_map(|s| [candidate_docs[s.a as usize], candidate_docs[s.b as usize]])
            .collect();
        docs.sort_unstable();
        docs.dedup();
        docs
    };
    let mut sample_text: HashMap<u32, String> = HashMap::new();
    let stage = FilterStage {
        name: STAGE,
        destination,
        start,
        documents: schema,
        decisions: decision_schema.clone(),
    };
    let written = stage.run(
        reader,
        &mut progress,
        |batch, progress| {
            let first = progress.rows_done;
            let ids_column = strings(&batch, "doc_id")?;
            let text = strings(&batch, "text")?;
            let mut keep = BooleanBuilder::with_capacity(batch.num_rows());
            let mut reasons = StringBuilder::new();
            let mut representatives = StringBuilder::new();
            let mut cluster_ids = UInt64Builder::with_capacity(batch.num_rows());
            for row in 0..batch.num_rows() {
                let position = first + row as u64;
                let value = document_text(text, ids_column, row, position)?;
                let document = u32::try_from(position)?;
                if sampled.binary_search(&document).is_ok() {
                    sample_text.insert(document, value.to_owned());
                }
                let cluster = candidate_docs
                    .binary_search(&document)
                    .ok()
                    .map(|dense| (dense, cluster_of[dense] as usize))
                    .filter(|&(_, id)| members[id] > 1);
                match cluster {
                    None => {
                        keep.append_value(true);
                        reasons.append_null();
                        representatives.append_null();
                        cluster_ids.append_null();
                    }
                    Some((dense, id)) => {
                        let rep = representative[id] as usize;
                        ensure!(
                            ids[dense] == ids_column.value(row),
                            "doc_id at row {position} changed between passes"
                        );
                        let kept = rep == dense;
                        keep.append_value(kept);
                        reasons.append_option((!kept).then_some("near_duplicate"));
                        representatives.append_option((!kept).then_some(ids[rep].as_str()));
                        cluster_ids.append_value(numbering[id]);
                    }
                }
            }
            let keep = keep.finish();
            progress.rows_done += batch.num_rows() as u64;
            progress.rows_kept += keep.true_count() as u64;
            progress.rows_dropped = progress.rows_done - progress.rows_kept;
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
                    Arc::new(cluster_ids.finish()),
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
    if options.sample_pairs.is_some() {
        write_pairs(
            &written.output,
            &samples,
            &candidate_docs,
            &ids,
            &sample_text,
        )?;
    }
    let stats = MinhashStats {
        rows: progress,
        documents_without_shingles: without_shingles,
        band_rows,
        spill_runs,
        spill_bytes,
        colliding_buckets: buckets.colliding,
        largest_bucket: buckets.largest,
        candidate_clusters,
        candidate_documents: candidate_docs.len() as u64,
        candidate_shingles,
        pairs_compared,
        clusters: next,
        clustered_documents,
        largest_clusters,
        signature_seconds,
        verify_seconds,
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
            operation: "minhash",
            input: &input.path,
            documents: DOCUMENTS,
            decisions: DECISIONS,
            pairs: options.sample_pairs.map(|_| PAIRS),
            rows: progress.rows_kept,
            options,
        },
    )?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "minhash", &path);
        crate::cache::record(
            root,
            "minhash",
            key,
            false,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
    }
    Ok((path, stats))
}

/// Per-thread scratch for shingling one document.
#[derive(Default)]
struct Shingler {
    normalized: String,
    shingles: Vec<u64>,
    signature: Vec<u32>,
}

impl Shingler {
    fn band_keys(&mut self, minhash: &MinHash, text: &str) -> Option<Vec<u64>> {
        minhash.shingles(text, &mut self.normalized, &mut self.shingles);
        if self.shingles.is_empty() {
            return None;
        }
        minhash.signature(&self.shingles, &mut self.signature);
        let mut keys = Vec::with_capacity(minhash.bands());
        minhash.band_keys(&self.signature, &mut keys);
        Some(keys)
    }
}

/// One band row. Field order is sort order: key, then band, then document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    key: u64,
    band: u32,
    document: u32,
}

const ENTRY_BYTES: usize = 16;

impl Entry {
    fn to_bytes(self) -> [u8; ENTRY_BYTES] {
        let mut bytes = [0; ENTRY_BYTES];
        bytes[..8].copy_from_slice(&self.key.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.band.to_le_bytes());
        bytes[12..].copy_from_slice(&self.document.to_le_bytes());
        bytes
    }

    fn from_bytes(bytes: [u8; ENTRY_BYTES]) -> Self {
        let [
            k0,
            k1,
            k2,
            k3,
            k4,
            k5,
            k6,
            k7,
            b0,
            b1,
            b2,
            b3,
            d0,
            d1,
            d2,
            d3,
        ] = bytes;
        Self {
            key: u64::from_le_bytes([k0, k1, k2, k3, k4, k5, k6, k7]),
            band: u32::from_le_bytes([b0, b1, b2, b3]),
            document: u32::from_le_bytes([d0, d1, d2, d3]),
        }
    }
}

/// Band rows sorted within a byte budget, spilled as sorted runs past it.
struct Spill<'a> {
    buffer: Vec<Entry>,
    capacity: usize,
    dir: &'a Path,
    /// Each run's file and row count.
    runs: Vec<(PathBuf, u64)>,
    rows: u64,
    bytes: u64,
}

/// What grouping found.
struct Buckets {
    colliding: u64,
    largest: u64,
}

impl<'a> Spill<'a> {
    fn new(memory_bytes: usize, dir: &'a Path) -> Self {
        Self {
            buffer: Vec::new(),
            capacity: (memory_bytes / ENTRY_BYTES).max(1),
            dir,
            runs: Vec::new(),
            rows: 0,
            bytes: 0,
        }
    }

    fn push(&mut self, entry: Entry) -> Result<()> {
        if self.buffer.len() == self.capacity {
            self.flush()?;
        }
        self.buffer.push(entry);
        self.rows += 1;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.buffer.sort_unstable();
        let path = self.dir.join(format!("run-{}.bin", self.runs.len()));
        let mut out = BufWriter::new(
            File::create(&path).with_context(|| format!("create {}", path.display()))?,
        );
        for entry in &self.buffer {
            out.write_all(&entry.to_bytes())?;
        }
        out.flush()
            .with_context(|| format!("write {}", path.display()))?;
        self.bytes += (self.buffer.len() * ENTRY_BYTES) as u64;
        self.runs.push((path, self.buffer.len() as u64));
        self.buffer.clear();
        Ok(())
    }

    /// Call `on_group` with each run of two or more rows sharing (key, band).
    fn groups(&mut self, mut on_group: impl FnMut(&[Entry])) -> Result<Buckets> {
        let mut buckets = Buckets {
            colliding: 0,
            largest: 0,
        };
        let mut group: Vec<Entry> = Vec::new();
        let mut emit = |group: &mut Vec<Entry>, buckets: &mut Buckets| {
            if group.len() > 1 {
                buckets.colliding += 1;
                buckets.largest = buckets.largest.max(group.len() as u64);
                on_group(group);
            }
            group.clear();
        };
        let mut next = |entry: Entry, group: &mut Vec<Entry>, buckets: &mut Buckets| {
            if group
                .last()
                .is_some_and(|last| (last.key, last.band) != (entry.key, entry.band))
            {
                emit(group, buckets);
            }
            group.push(entry);
        };
        if self.runs.is_empty() {
            self.buffer.sort_unstable();
            for &entry in &self.buffer {
                next(entry, &mut group, &mut buckets);
            }
        } else {
            if !self.buffer.is_empty() {
                self.flush()?;
            }
            self.buffer = Vec::new();
            let mut readers = self
                .runs
                .iter()
                .map(|(path, rows)| {
                    let file =
                        File::open(path).with_context(|| format!("open {}", path.display()))?;
                    Ok(RunReader {
                        input: BufReader::new(file),
                        left: *rows,
                        path,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let mut heap = BinaryHeap::new();
            for (run, reader) in readers.iter_mut().enumerate() {
                if let Some(entry) = reader.next()? {
                    heap.push(Reverse((entry, run)));
                }
            }
            while let Some(Reverse((entry, run))) = heap.pop() {
                next(entry, &mut group, &mut buckets);
                if let Some(entry) = readers[run].next()? {
                    heap.push(Reverse((entry, run)));
                }
            }
        }
        emit(&mut group, &mut buckets);
        Ok(buckets)
    }
}

/// One spilled run, read back row by row. A run shorter than the rows
/// written to it is an error, never a silent end.
struct RunReader<'a> {
    input: BufReader<File>,
    left: u64,
    path: &'a Path,
}

impl RunReader<'_> {
    fn next(&mut self) -> Result<Option<Entry>> {
        if self.left == 0 {
            return Ok(None);
        }
        let mut bytes = [0; ENTRY_BYTES];
        self.input.read_exact(&mut bytes).with_context(|| {
            format!("read {} with {} rows left", self.path.display(), self.left)
        })?;
        self.left -= 1;
        Ok(Some(Entry::from_bytes(bytes)))
    }
}

/// A shingle set kept for verification: the top 32 bits of each hash, sorted
/// and distinct. Half the memory of the full hashes. Two sets of 2,600
/// shingles share a false 32-bit match with probability about 0.08%, which
/// moves their Jaccard by at most 1/2,600.
fn short_set(shingles: &[u64]) -> Vec<u32> {
    let mut set: Vec<u32> = shingles
        .iter()
        .map(|&h| u32::try_from(h >> 32).expect("32 bits remain"))
        .collect();
    set.sort_unstable();
    set.dedup();
    set
}

/// Document IDs and, when needed, shingle sets of the candidate documents.
fn load_candidates(
    input: &DocumentRun,
    candidates: &[u32],
    shingles: bool,
    minhash: &MinHash,
    pool: &rayon::ThreadPool,
    batch_rows: NonZeroUsize,
) -> Result<(Vec<String>, Vec<Vec<u32>>)> {
    let mut ids = Vec::with_capacity(candidates.len());
    let mut sets = Vec::with_capacity(if shingles { candidates.len() } else { 0 });
    if candidates.is_empty() {
        return Ok((ids, sets));
    }
    let columns: &[&str] = if shingles {
        &["text", "doc_id"]
    } else {
        &["doc_id"]
    };
    let mut next = 0;
    let mut row = 0_u64;
    for batch in input.columns(columns, batch_rows, 0, input.rows)? {
        let batch = batch.with_context(|| format!("read candidates at row {row}"))?;
        let doc_ids = strings(&batch, "doc_id")?;
        let end = row + batch.num_rows() as u64;
        let mut wanted = Vec::new();
        while next < candidates.len() && u64::from(candidates[next]) < end {
            let index = (u64::from(candidates[next]) - row) as usize;
            ensure!(
                !doc_ids.is_null(index),
                "null doc_id at document row {}",
                candidates[next]
            );
            ids.push(doc_ids.value(index).to_owned());
            wanted.push(index);
            next += 1;
        }
        if shingles && !wanted.is_empty() {
            let text = strings(&batch, "text")?;
            let loaded: Vec<Vec<u32>> = pool.install(|| {
                wanted
                    .par_iter()
                    .map_init(
                        || (String::new(), Vec::new()),
                        |(normalized, full), &index| {
                            minhash.shingles(text.value(index), normalized, full);
                            short_set(full)
                        },
                    )
                    .collect()
            });
            sets.extend(loaded);
        }
        row = end;
    }
    ensure!(
        next == candidates.len(),
        "input ended before every candidate was read"
    );
    Ok((ids, sets))
}

/// A sampled pair of dense candidate indices.
#[derive(Clone, Copy, Debug)]
struct Sample {
    a: u32,
    b: u32,
    jaccard: f64,
    priority: u64,
}

impl Sample {
    fn band(&self) -> usize {
        ((self.jaccard * SAMPLE_BANDS as f64) as usize).min(SAMPLE_BANDS - 1)
    }
}

/// Edges and samples from one candidate cluster.
struct Compared {
    edges: Vec<(u32, u32)>,
    samples: Vec<Sample>,
    pairs_compared: u64,
}

/// Compare every pair of distinct shingle sets in one candidate cluster.
fn compare(
    members: &[u32],
    sets: &[Vec<u32>],
    ids: &[String],
    options: MinhashOptions,
) -> Compared {
    let mut out = Compared {
        edges: Vec::new(),
        samples: Vec::new(),
        pairs_compared: 0,
    };
    if options.threshold == 0.0 && options.sample_pairs.is_none() {
        out.edges = members.windows(2).map(|w| (w[0], w[1])).collect();
        return out;
    }
    let priority = |a: u32, b: u32| {
        let (a, b) = (&ids[a as usize], &ids[b as usize]);
        xxh3_64(format!("{}\0{a}\0{b}", options.seed).as_bytes())
    };
    // Identical sets join the first holder without comparisons.
    let mut distinct: Vec<u32> = Vec::new();
    let mut first_holder: HashMap<&[u32], u32> = HashMap::new();
    for &member in members {
        match first_holder.get(sets[member as usize].as_slice()) {
            Some(&holder) => {
                out.edges.push((holder, member));
                out.samples.push(Sample {
                    a: holder,
                    b: member,
                    jaccard: 1.0,
                    priority: priority(holder, member),
                });
            }
            None => {
                first_holder.insert(sets[member as usize].as_slice(), member);
                distinct.push(member);
            }
        }
    }
    for (i, &a) in distinct.iter().enumerate() {
        for &b in &distinct[i + 1..] {
            let similarity = jaccard(&sets[a as usize], &sets[b as usize]);
            out.pairs_compared += 1;
            if similarity >= options.threshold {
                out.edges.push((a, b));
            }
            out.samples.push(Sample {
                a,
                b,
                jaccard: similarity,
                priority: priority(a, b),
            });
        }
    }
    if let Some(limit) = options.sample_pairs {
        out.samples = keep_lowest(std::mem::take(&mut out.samples), limit.get());
    } else {
        out.samples.clear();
    }
    out
}

/// The `limit` lowest-priority samples in each similarity band, ordered by band then priority.
fn keep_lowest(mut samples: Vec<Sample>, limit: usize) -> Vec<Sample> {
    samples.sort_unstable_by_key(|s| (s.band(), s.priority, s.a, s.b));
    let mut kept = Vec::new();
    for band in samples.chunk_by(|x, y| x.band() == y.band()) {
        kept.extend_from_slice(&band[..band.len().min(limit)]);
    }
    kept
}

/// The largest final clusters, each with its least similar pair.
#[allow(clippy::too_many_arguments)]
fn largest(
    numbering: &[u64],
    members: &[u32],
    representative: &[u32],
    cluster_of: &[u32],
    ids: &[String],
    sets: &[Vec<u32>],
    shingles: bool,
    pool: &rayon::ThreadPool,
) -> Vec<MinhashCluster> {
    let mut order: Vec<usize> = (0..members.len()).filter(|&id| members[id] > 1).collect();
    order.sort_unstable_by_key(|&id| (Reverse(members[id]), numbering[id]));
    order.truncate(LARGEST_CLUSTERS);
    order
        .into_iter()
        .map(|id| {
            let dense: Vec<u32> = (0..cluster_of.len() as u32)
                .filter(|&d| cluster_of[d as usize] as usize == id)
                .collect();
            let least_similar = shingles.then(|| {
                pool.install(|| {
                    dense
                        .par_iter()
                        .enumerate()
                        .flat_map_iter(|(i, &a)| dense[i + 1..].iter().map(move |&b| (a, b)))
                        .map(|(a, b)| (jaccard(&sets[a as usize], &sets[b as usize]), a, b))
                        .min_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))))
                })
                .map(|(similarity, a, b)| MinhashPair {
                    doc_id_a: ids[a as usize].clone(),
                    doc_id_b: ids[b as usize].clone(),
                    jaccard: similarity,
                })
            });
            MinhashCluster {
                cluster_id: numbering[id],
                size: u64::from(members[id]),
                representative_doc_id: ids[representative[id] as usize].clone(),
                least_similar: least_similar.flatten(),
            }
        })
        .collect()
}

fn write_pairs(
    output: &crate::output::RunOutput,
    samples: &[Sample],
    candidates: &[u32],
    ids: &[String],
    text: &HashMap<u32, String>,
) -> Result<()> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("doc_id_a", DataType::Utf8, false),
        Field::new("doc_id_b", DataType::Utf8, false),
        Field::new("jaccard", DataType::Float64, false),
        Field::new("text_a", DataType::Utf8, false),
        Field::new("text_b", DataType::Utf8, false),
    ]));
    let column =
        |pick: &dyn Fn(&Sample) -> u32, value: &dyn Fn(u32) -> String| -> Arc<StringArray> {
            Arc::new(StringArray::from_iter_values(
                samples.iter().map(|s| value(pick(s))),
            ))
        };
    let id = |dense: u32| ids[dense as usize].clone();
    let body = |dense: u32| {
        text.get(&candidates[dense as usize])
            .cloned()
            .unwrap_or_default()
    };
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            column(&|s| s.a, &id),
            column(&|s| s.b, &id),
            Arc::new(Float64Array::from_iter_values(
                samples.iter().map(|s| s.jaccard),
            )),
            column(&|s| s.a, &body),
            column(&|s| s.b, &body),
        ],
    )?;
    let mut writer = output.writer(PAIRS, schema)?;
    writer.write(&batch).context("write sampled pairs")?;
    finish_parquet(writer, PAIRS)?;
    Ok(())
}
