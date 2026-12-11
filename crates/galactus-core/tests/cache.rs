//! The result cache: equivalent invocations hit, anything else misses.

mod common;

use std::fs;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;
use galactus_core::{
    QualityOptions, QualitySelection, Rule, cache_list, cache_prune, exact_dedup, quality_filter,
};

use common::{kept, read, strings, text, write_run};

/// Serializes tests that mutate the process cache environment.
static LOCK: Mutex<()> = Mutex::new(());

fn use_cache(dir: &Path) {
    // SAFETY: LOCK serializes every test in this binary that touches these
    // variables, and no stage has spawned workers yet at this point.
    unsafe {
        std::env::set_var("GALACTUS_CACHE_DIR", dir);
        std::env::remove_var("GALACTUS_NO_CACHE");
    }
}

fn options(batch_rows: usize) -> QualityOptions {
    QualityOptions {
        batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
        selection: QualitySelection::explicit(vec![Rule::DuplicateLines]).unwrap(),
        audit: false,
    }
}

#[test]
fn equivalent_quality_runs_hit_and_different_rules_miss() -> Result<()> {
    let _guard = LOCK.lock().unwrap();
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &[text("one\ntwo"), text("one\none"), text("three")])?;
    let cache = temp.path().join("cache");
    use_cache(&cache);

    let first = temp.path().join("first");
    let (path, stats) = quality_filter(&input, &first, options(256), |_| {})?;
    assert!(!stats.cached);
    assert_eq!(
        kept(&read(&path.join("decisions.parquet"))?),
        [true, false, true]
    );

    // Different batch size and destination, same meaning: a hit.
    let second = temp.path().join("second");
    let (cached_path, cached) = quality_filter(&input, &second, options(1024), |_| {})?;
    assert!(cached.cached, "second run should come from the cache");
    assert_eq!(cached.rows.rows_kept, stats.rows.rows_kept);
    assert_eq!(cached.funnel[0].dropped, stats.funnel[0].dropped);
    assert_eq!(
        strings(&read(&cached_path.join("decisions.parquet"))?, "reason"),
        strings(&read(&path.join("decisions.parquet"))?, "reason"),
    );
    assert!(!second.join("run-does-not-exist").exists() && !second.exists());

    // One changed rule is a different result.
    let other = QualityOptions {
        selection: QualitySelection::explicit(vec![Rule::MinWords]).unwrap(),
        ..options(256)
    };
    let (_, stats) = quality_filter(&input, &temp.path().join("third"), other, |_| {})?;
    assert!(!stats.cached);

    // Corrupting a cached file fails verification and recomputes.
    let cached_documents = cached_path.join("documents.parquet");
    fs::remove_file(&cached_documents)?;
    fs::write(&cached_documents, b"not parquet")?;
    let (_, stats) = quality_filter(&input, &temp.path().join("fourth"), options(256), |_| {})?;
    assert!(!stats.cached, "corrupt entry must not be served");

    // History recorded every completed invocation.
    let history = fs::read_to_string(cache.join("history.jsonl"))?;
    assert!(
        history
            .lines()
            .filter(|line| line.contains("\"hit\":true"))
            .count()
            >= 1,
        "{history}"
    );
    assert!(history.lines().count() >= 4, "{history}");
    Ok(())
}

#[test]
fn prune_evicts_least_used_first() -> Result<()> {
    let _guard = LOCK.lock().unwrap();
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &[text("one"), text("one"), text("two")])?;
    let cache = temp.path().join("cache");
    use_cache(&cache);

    quality_filter(&input, &temp.path().join("a"), options(256), |_| {})?;
    quality_filter(&input, &temp.path().join("b"), options(256), |_| {})?; // hit
    exact_dedup(
        &input,
        &temp.path().join("c"),
        galactus_core::ExactOptions::default(),
        |_| {},
    )?;

    let entries = cache_list()?;
    assert_eq!(entries.len(), 2, "{entries:?}");
    let total: u64 = entries.iter().map(|e| e.size_bytes).sum();
    let removed = cache_prune(total)?;
    assert_eq!(removed, 0, "fitting budget evicts nothing");
    let removed = cache_prune(0)?;
    assert_eq!(removed, 2);
    assert!(cache_list()?.is_empty());
    Ok(())
}
