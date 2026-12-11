//! Bloom filter guarantees and false-positive calibration.
//!
//! The calibration tables print with `--nocapture`. The size sweep up to
//! 64 MiB runs only when `GALACTUS_SLOW_TESTS` is set; use `--release`.

use std::num::NonZeroUsize;

use galactus_kernels::BloomFilter;
use proptest::prelude::*;

proptest! {
    /// The one guarantee: an inserted key never reports absent, however full
    /// the filter. Small filters saturate, so the property sees full blocks.
    #[test]
    fn inserted_keys_always_report_present(
        blocks in 1_usize..=8,
        keys in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..=24), 0..512),
    ) {
        let mut filter = BloomFilter::new(NonZeroUsize::new(blocks * 32).unwrap()).unwrap();
        for key in &keys {
            let before = filter.contains(key);
            prop_assert_eq!(filter.check_and_insert(key), before);
            prop_assert!(filter.contains(key));
        }
        for key in &keys {
            prop_assert!(filter.contains(key));
        }
    }
}

#[test]
fn budgets_round_down_to_whole_blocks() {
    let size = |bytes| BloomFilter::new(NonZeroUsize::new(bytes).unwrap()).map(|f| f.bytes());
    assert!(size(31).is_err());
    assert_eq!(size(32).unwrap(), 32);
    assert_eq!(size(63).unwrap(), 32);
    assert_eq!(size(4096 + 31).unwrap(), 4096);
}

#[test]
fn measured_rate_matches_the_estimate_across_loads() {
    let bytes = 256 * 1024;
    println!("filter {} KiB", bytes / 1024);
    println!("bits/key  estimated  measured   classic");
    for bits_per_key in [4, 6, 8, 10, 12, 16, 24] {
        let row = calibrate(bytes, bits_per_key, 400_000);
        row.print();
        row.assert_close();
    }
}

#[test]
fn rate_holds_across_sizes_at_ten_bits_per_key() {
    if std::env::var_os("GALACTUS_SLOW_TESTS").is_none() {
        return;
    }
    println!("    size  bits/key  estimated  measured   classic");
    for mib in [1, 4, 16, 64] {
        let row = calibrate(mib << 20, 10, 2_000_000);
        print!("{mib:>4} MiB  ");
        row.print();
        row.assert_close();
    }
}

struct Calibration {
    bits_per_key: usize,
    estimated: f64,
    measured: f64,
    queries: u64,
}

/// Fill a filter to `bits_per_key`, then query keys that were never inserted.
fn calibrate(bytes: usize, bits_per_key: usize, queries: u64) -> Calibration {
    let mut filter = BloomFilter::new(NonZeroUsize::new(bytes).unwrap()).unwrap();
    let inserted = (bytes * 8 / bits_per_key) as u64;
    for key in 0..inserted {
        filter.check_and_insert(&key.to_le_bytes());
    }
    let positives = (inserted..inserted + queries)
        .filter(|key| filter.contains(&key.to_le_bytes()))
        .count();
    Calibration {
        bits_per_key,
        estimated: filter.estimated_false_positive_rate(),
        measured: positives as f64 / queries as f64,
        queries,
    }
}

impl Calibration {
    /// A classic Bloom filter with the same bits per key and the best probe count.
    fn classic(&self) -> f64 {
        let bits = self.bits_per_key as f64;
        let probes = (bits * std::f64::consts::LN_2).round().max(1.0);
        (1.0 - (-probes / bits).exp()).powf(probes)
    }

    fn print(&self) {
        println!(
            "{:>8}  {:>8.4}%  {:>7.4}%  {:>7.4}%",
            self.bits_per_key,
            100.0 * self.estimated,
            100.0 * self.measured,
            100.0 * self.classic(),
        );
    }

    /// The keys are fixed, so this is a fixed computation, not a sample that
    /// can flake. Six binomial standard deviations still leaves room for a
    /// different hash without retuning.
    fn assert_close(&self) {
        let p = self.estimated;
        let tolerance = 6.0 * (p * (1.0 - p) / self.queries as f64).sqrt() + 1e-5;
        assert!(
            (self.measured - p).abs() <= tolerance,
            "at {} bits/key measured {} vs estimated {p}",
            self.bits_per_key,
            self.measured,
        );
    }
}
