//! Brute force on real text: every pair of a sample, exact Jaccard, against
//! the LSH candidates, the theoretical curve and the stage's clusters.
//!
//! ```sh
//! GALACTUS_SLOW_TESTS=1 GALACTUS_MINHASH_RUN=data/demo/r0-cc/run-UNilTH \
//!   cargo test --release -p galactus-core --test minhash_real -- --nocapture
//! ```

mod common;

use std::fs::File;
use std::path::PathBuf;

use anyhow::Result;
use arrow_array::{Array, UInt64Array};
use common::{column, read, strings, text, write_run};
use galactus_core::{MinhashOptions, minhash_dedup};
use galactus_kernels::{MinHash, jaccard};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use rayon::prelude::*;

const BUCKETS: usize = 20;

#[test]
fn candidates_follow_the_banding_curve_on_real_text() -> Result<()> {
    if std::env::var_os("GALACTUS_SLOW_TESTS").is_none() {
        return Ok(());
    }
    let Some(run) = std::env::var_os("GALACTUS_MINHASH_RUN").map(PathBuf::from) else {
        eprintln!("set GALACTUS_MINHASH_RUN to an ingested run");
        return Ok(());
    };
    let docs: usize = std::env::var("GALACTUS_MINHASH_DOCS").map_or(Ok(5_000), |v| v.parse())?;
    let builder =
        ParquetRecordBatchReaderBuilder::try_new(File::open(run.join("documents.parquet"))?)?;
    let projection = ProjectionMask::columns(builder.parquet_schema(), ["text"]);
    let mut texts = Vec::new();
    for batch in builder
        .with_projection(projection)
        .with_limit(docs)
        .build()?
    {
        texts.extend(
            strings(&batch?, "text")
                .into_iter()
                .map(|t| t.unwrap_or_default()),
        );
    }

    let options = MinhashOptions::default();
    let minhash = MinHash::new(
        options.shingle_words,
        options.bands,
        options.rows,
        options.seed,
    );
    let docs: Vec<(Vec<u64>, Vec<u64>)> = texts
        .par_iter()
        .map(|t| {
            let (mut scratch, mut shingles, mut sig, mut keys) =
                (String::new(), Vec::new(), Vec::new(), Vec::new());
            minhash.shingles(t, &mut scratch, &mut shingles);
            if !shingles.is_empty() {
                minhash.signature(&shingles, &mut sig);
                minhash.band_keys(&sig, &mut keys);
            }
            (shingles, keys)
        })
        .collect();

    // The stage's clusters on the same sample.
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &texts.iter().map(|t| text(t)).collect::<Vec<_>>())?;
    let (out, _) = minhash_dedup(&input, &temp.path().join("out"), options, |_| {})?;
    let decisions = read(&out.join("decisions.parquet"))?;
    let clusters = column::<UInt64Array>(&decisions, "cluster_id");
    let cluster = |i: usize| (!clusters.is_null(i)).then(|| clusters.value(i));

    // Per bucket: pairs, candidate pairs, expected candidates, variance, same final cluster.
    let n = docs.len();
    let rows: Vec<[f64; 5]> = (0..n)
        .into_par_iter()
        .fold(
            || vec![[0.0; 5]; BUCKETS],
            |mut acc, i| {
                for j in i + 1..n {
                    let (a, b) = (&docs[i], &docs[j]);
                    if a.0.is_empty() || b.0.is_empty() {
                        continue;
                    }
                    let s = jaccard(&a.0, &b.0);
                    let p = minhash.collision_probability(s);
                    let bucket = ((s * BUCKETS as f64) as usize).min(BUCKETS - 1);
                    let row = &mut acc[bucket];
                    row[0] += 1.0;
                    row[1] += f64::from(u8::from(a.1.iter().zip(&b.1).any(|(x, y)| x == y)));
                    row[2] += p;
                    row[3] += p * (1.0 - p);
                    row[4] += f64::from(u8::from(cluster(i).is_some() && cluster(i) == cluster(j)));
                }
                acc
            },
        )
        .reduce(
            || vec![[0.0; 5]; BUCKETS],
            |mut x, y| {
                for (a, b) in x.iter_mut().zip(y) {
                    for k in 0..5 {
                        a[k] += b[k];
                    }
                }
                x
            },
        );

    println!(
        "{n} documents, {} pairs, threshold {}",
        n * (n - 1) / 2,
        options.threshold
    );
    println!("| Jaccard | Pairs | Candidates | Theory | Same cluster |");
    println!("| --- | ---: | ---: | ---: | ---: |");
    let mut failures = Vec::new();
    for (bucket, [pairs, candidates, expected, variance, same]) in rows.iter().copied().enumerate()
    {
        if pairs == 0.0 {
            continue;
        }
        let low = bucket as f64 / BUCKETS as f64;
        println!(
            "| {low:.2}–{:.2} | {pairs} | {:.4} | {:.4} | {:.4} |",
            low + 1.0 / BUCKETS as f64,
            candidates / pairs,
            expected / pairs,
            same / pairs
        );
        // Candidate count within four standard deviations of the curve.
        if (candidates - expected).abs() > 4.0 * variance.sqrt().max(1.0) {
            failures.push(format!(
                "bucket {low:.2}: {candidates} candidates, expected {expected:.1}"
            ));
        }
        // Precision: below the threshold, pairs share a cluster only through chains.
        if low + 1.0 / BUCKETS as f64 <= options.threshold && same > candidates {
            failures.push(format!(
                "bucket {low:.2}: {same} clustered pairs but {candidates} candidates"
            ));
        }
    }
    let recall: f64 = rows[(options.threshold * BUCKETS as f64) as usize..]
        .iter()
        .map(|r| r[4])
        .sum::<f64>()
        / rows[(options.threshold * BUCKETS as f64) as usize..]
            .iter()
            .map(|r| r[0])
            .sum::<f64>()
            .max(1.0);
    println!("recall at or above the threshold: {recall:.4}");
    anyhow::ensure!(failures.is_empty(), "{failures:#?}");
    Ok(())
}
