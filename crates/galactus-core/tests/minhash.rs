//! MinHash dedup through a real run directory, against planted clusters and
//! a brute-force model.

mod common;

use std::collections::HashMap;
use std::fs;
use std::num::NonZeroUsize;

use anyhow::Result;
use arrow_array::{Array, UInt64Array};
use common::{column, kept, read, strings, text, write_run};
use galactus_core::{MinhashOptions, minhash_dedup};
use galactus_kernels::{MinHash, UnionFind, jaccard};
use proptest::prelude::*;
use serde_json::Value;

fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

/// What a run decided for each input row: `None` when kept outside any
/// cluster, else (cluster ID, representative row, kept).
type Decision = Option<(u64, usize, bool)>;

fn run(texts: &[String], options: MinhashOptions) -> Result<(Vec<Decision>, Value)> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let rows: Vec<_> = texts.iter().map(|t| text(t)).collect();
    write_run(&input, &rows)?;
    let (out, _) = minhash_dedup(&input, &temp.path().join("out"), options, |_| {})?;
    let decisions = read(&out.join("decisions.parquet"))?;
    let clusters = column::<UInt64Array>(&decisions, "cluster_id");
    let representatives = strings(&decisions, "representative_doc_id");
    let keep = kept(&decisions);
    let row_of = |id: &str| id[1..].parse::<usize>().unwrap();
    let mut result = Vec::new();
    for row in 0..texts.len() {
        result.push((!clusters.is_null(row)).then(|| {
            let representative = representatives[row].as_deref().map_or(row, row_of);
            (clusters.value(row), representative, keep[row])
        }));
    }
    let documents = strings(&read(&out.join("documents.parquet"))?, "doc_id");
    let expected: Vec<Option<String>> = (0..texts.len())
        .filter(|&r| keep[r])
        .map(|r| Some(format!("d{r}")))
        .collect();
    assert_eq!(documents, expected);
    let stats = serde_json::from_slice(&fs::read(out.join("stats.json"))?)?;
    Ok((result, stats))
}

/// `count` letter-only words, so normalization leaves them distinct.
fn words(seed: usize, count: usize) -> Vec<String> {
    (0..count)
        .map(|i| {
            let mut v = (seed * 1_000_003 + i).wrapping_mul(2_654_435_761) % 1_000_000_007;
            (0..6)
                .map(|_| {
                    let c = char::from(b'a' + (v % 26) as u8);
                    v /= 26;
                    c
                })
                .collect()
        })
        .collect()
}

/// `base` with the words at `positions` replaced.
fn edit(base: &[String], positions: &[usize], salt: usize) -> String {
    let mut out = base.to_vec();
    for (k, &p) in positions.iter().enumerate() {
        out[p] = words(10_000 + salt, positions.len())[k].clone();
    }
    out.join(" ")
}

#[test]
fn planted_copies_and_chains_land_in_known_clusters() -> Result<()> {
    let a = words(1, 300);
    // B changes 6 words of A and C changes 6 more of B: each step keeps
    // 30 of 296 shingles each: Jaccard 0.82 per step, while A and C are
    // 60 apart, Jaccard 0.66, below 0.75.
    let b_edits: Vec<usize> = (0..6).map(|i| 25 + i * 50).collect();
    let c_edits: Vec<usize> = b_edits
        .iter()
        .chain(&(0..6).map(|i| 10 + i * 50).collect::<Vec<_>>())
        .copied()
        .collect();
    let texts = vec![
        words(2, 300).join(" "),    // d0: unrelated
        edit(&a, &c_edits, 1),      // d1: C
        a.join(" "),                // d2: A
        "too short".to_owned(),     // d3: no shingles
        words(3, 300).join(" "),    // d4: unrelated
        edit(&a, &b_edits, 1),      // d5: B
        a.join(" ").to_uppercase(), // d6: A after normalization
        words(2, 300).join(" "),    // d7: exact copy of d0
        "too short".to_owned(),     // d8: no shingles, never matched
    ];
    let (decisions, stats) = run(
        &texts,
        MinhashOptions {
            batch_rows: n(2),
            threshold: 0.75,
            ..MinhashOptions::default()
        },
    )?;
    // Clusters are numbered by their first row: {d0, d7} is 0, {d1, d2, d5, d6} is 1.
    let expected: Vec<Decision> = vec![
        Some((0, 0, true)),
        Some((1, 1, true)),
        Some((1, 1, false)),
        None,
        None,
        Some((1, 1, false)),
        Some((1, 1, false)),
        Some((0, 0, false)),
        None,
    ];
    assert_eq!(decisions, expected, "stats {stats:#}");
    assert_eq!(stats["documents_without_shingles"], 2);
    assert_eq!(stats["clusters"], 2);
    let largest = &stats["largest_clusters"][0];
    assert_eq!(
        (
            largest["size"].as_u64(),
            largest["representative_doc_id"].as_str()
        ),
        (Some(4), Some("d1"))
    );
    let least = largest["least_similar"]["jaccard"].as_f64().unwrap();
    assert!((0.6..0.75).contains(&least), "least similar pair {least}");
    Ok(())
}

#[test]
fn results_do_not_depend_on_threads_batches_or_memory() -> Result<()> {
    let base = words(7, 200);
    let texts: Vec<String> = (0..40)
        .map(|i| match i % 4 {
            0 => base.join(" "),
            1 => edit(&base, &[i, i + 50], i),
            2 => edit(
                &base,
                &[i, i + 50, i + 100, i + 150, 3, 4, 5, 6, 7, 8, 9, 10],
                i,
            ),
            _ => words(100 + i, 50).join(" "),
        })
        .collect();
    let reference = run(&texts, MinhashOptions::default())?.0;
    assert!(reference.iter().flatten().count() > 10);
    for (threads, batch_rows, memory_bytes) in
        [(1, 1, 16), (4, 3, 160), (8, 256, 1 << 20), (2, 7, 4096)]
    {
        let options = MinhashOptions {
            threads: Some(n(threads)),
            batch_rows: n(batch_rows),
            memory_bytes: n(memory_bytes),
            ..MinhashOptions::default()
        };
        let (decisions, stats) = run(&texts, options)?;
        assert_eq!(
            decisions, reference,
            "threads {threads}, batch rows {batch_rows}, memory {memory_bytes}"
        );
        if memory_bytes < 1 << 20 {
            assert!(stats["spill_runs"].as_u64().unwrap() > 1, "{stats:#}");
        }
    }
    Ok(())
}

#[test]
fn sample_pairs_cover_similarity_bands() -> Result<()> {
    let base = words(9, 200);
    let texts: Vec<String> = (0..12)
        .map(|i| {
            edit(
                &base,
                &(0..i * 3).map(|k| k * 7 % 200).collect::<Vec<_>>(),
                i,
            )
        })
        .collect();
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &texts.iter().map(|t| text(t)).collect::<Vec<_>>())?;
    let options = MinhashOptions {
        sample_pairs: Some(n(2)),
        ..MinhashOptions::default()
    };
    let (out, _) = minhash_dedup(&input, &temp.path().join("out"), options, |_| {})?;
    let pairs = read(&out.join("pairs.parquet"))?;
    let similarity = column::<arrow_array::Float64Array>(&pairs, "jaccard");
    let mut per_band: HashMap<usize, usize> = HashMap::new();
    for value in similarity.values() {
        *per_band
            .entry(((value * 10.0) as usize).min(9))
            .or_default() += 1;
    }
    assert!(per_band.values().all(|&count| count <= 2), "{per_band:?}");
    assert!(per_band.len() >= 2, "{per_band:?}");
    let a = strings(&pairs, "text_a");
    assert!(
        a.iter()
            .all(|t| t.as_deref().is_some_and(|t| !t.is_empty()))
    );
    Ok(())
}

/// Model: band keys from the kernel, then naive all-pairs grouping, all-pairs
/// Jaccard inside each group, and the smallest `d{row}` string as representative.
fn model(texts: &[String], options: MinhashOptions) -> Vec<Decision> {
    let minhash = MinHash::new(
        options.shingle_words,
        options.bands,
        options.rows,
        options.seed,
    );
    let (mut scratch, mut sig) = (String::new(), Vec::new());
    let docs: Vec<(Vec<u64>, Vec<u64>)> = texts
        .iter()
        .map(|t| {
            let (mut shingles, mut keys) = (Vec::new(), Vec::new());
            minhash.shingles(t, &mut scratch, &mut shingles);
            if !shingles.is_empty() {
                minhash.signature(&shingles, &mut sig);
                minhash.band_keys(&sig, &mut keys);
            }
            (shingles, keys)
        })
        .collect();
    let count = texts.len();
    let mut candidates = UnionFind::new(count);
    for i in 0..count {
        for j in i + 1..count {
            if docs[i].1.iter().zip(&docs[j].1).any(|(x, y)| x == y) {
                candidates.union(i as u32, j as u32);
            }
        }
    }
    let mut clusters = UnionFind::new(count);
    for i in 0..count {
        for j in i + 1..count {
            if candidates.find(i as u32) == candidates.find(j as u32)
                && (options.threshold == 0.0
                    || jaccard(&docs[i].0, &docs[j].0) >= options.threshold)
            {
                clusters.union(i as u32, j as u32);
            }
        }
    }
    let roots: Vec<u32> = (0..count as u32).map(|i| clusters.find(i)).collect();
    let mut numbering: HashMap<u32, u64> = HashMap::new();
    (0..count)
        .map(|i| {
            let members: Vec<usize> = (0..count).filter(|&j| roots[j] == roots[i]).collect();
            if members.len() < 2 {
                return None;
            }
            let next = numbering.len() as u64;
            let id = *numbering.entry(roots[i]).or_insert(next);
            let representative = *members.iter().min_by_key(|&&j| format!("d{j}")).unwrap();
            Some((id, representative, representative == i))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    #[test]
    fn matches_brute_force_model(
        texts in prop::collection::vec(
            prop::collection::vec(prop::sample::select(vec!["ant", "bee", "cat", "dog", "elk", "fox"]), 0..9)
                .prop_map(|w| w.join(" ")),
            0..14,
        ),
        threshold in prop::sample::select(vec![0.0, 0.3, 0.5, 0.75, 1.0]),
        seed in 0_u64..4,
        memory_bytes in prop::sample::select(vec![16_usize, 64, 1 << 20]),
        batch_rows in 1_usize..5,
    ) {
        let options = MinhashOptions {
            shingle_words: n(2),
            bands: n(4),
            rows: n(2),
            threshold,
            seed,
            memory_bytes: n(memory_bytes),
            batch_rows: n(batch_rows),
            threads: Some(n(2)),
            ..MinhashOptions::default()
        };
        let (actual, _) = run(&texts, options).unwrap();
        prop_assert_eq!(actual, model(&texts, options), "input {:?}", texts);
    }
}
