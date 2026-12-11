//! MinHash, Jaccard and union-find against hand cases, simple models and the
//! theoretical banding curve.

use std::collections::{BTreeSet, HashSet};
use std::num::NonZeroUsize;

use galactus_kernels::{MinHash, UnionFind, jaccard, normalize};
use proptest::prelude::*;

fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn check(input: &str, expected: &str) {
    let mut out = String::from("stale");
    normalize(input, &mut out);
    assert_eq!(out, expected, "input {input:?}");
}

#[test]
fn normalizes_like_datatrove() {
    check("", "");
    check("  \n\t ", "");
    check("Hello, World!", "hello world");
    check("It's  a\u{a0}test", "it s a test");
    // Numbers: one decimal separator joins two runs; any script's digits count.
    check("pi is 3.14, e is 2,71", "pi is 0 e is 0");
    check("1,000,000 users", "0 0 users");
    check("v1.2.3", "v0 0");
    check("٣٤ and ३", "0 and 0");
    check("route66 and 7th", "route0 and 0th");
    // Accents go; letters without decomposition stay.
    check("Crème Brûlée ÆØ ß", "creme brulee æø ß");
    // Control characters and the listed punctuation become spaces.
    check("a\u{1}b—c「d」e", "a b c d e");
    // Characters outside the list survive, as in datatrove.
    check("50€ ★ a·b", "0€ ★ a·b");
    // A word made only of combining marks disappears.
    check("a \u{301} b", "a b");
}

#[test]
fn shingles_are_distinct_word_ngrams() {
    let minhash = MinHash::new(n(3), n(1), n(1), 1);
    let (mut scratch, mut out) = (String::new(), Vec::new());
    let mut count = |text: &str| {
        minhash.shingles(text, &mut scratch, &mut out);
        out.len()
    };
    assert_eq!(count("a b"), 0);
    assert_eq!(count("a b c"), 1);
    assert_eq!(count("A, b. C!"), 1);
    assert_eq!(count("a b c a b c"), 3);
    assert_eq!(count("a b c d e"), 3);
}

#[test]
fn identical_text_gives_identical_keys_and_near_copies_collide() {
    let minhash = MinHash::new(n(5), n(14), n(8), 1);
    let keys = |text: &str| {
        let (mut scratch, mut shingles, mut sig, mut keys) =
            (String::new(), Vec::new(), Vec::new(), Vec::new());
        minhash.shingles(text, &mut scratch, &mut shingles);
        minhash.signature(&shingles, &mut sig);
        minhash.band_keys(&sig, &mut keys);
        keys
    };
    // Letter-only words: normalization maps every digit run to "0".
    let word = |i: u32| -> String {
        let i = (i * 7919) % 1000;
        [i / 100, i / 10 % 10, i % 10]
            .iter()
            .map(|d| char::from(b'a' + *d as u8))
            .collect()
    };
    let base: String = (0..400).map(|i| word(i) + " ").collect();
    assert_eq!(keys(&base), keys(&base.to_uppercase()));
    let edited = format!("changed {base}");
    let shared = keys(&base)
        .iter()
        .zip(keys(&edited))
        .filter(|(a, b)| **a == *b)
        .count();
    assert!(shared > 0, "a one-word edit should share a band");
}

/// Two sets with exact Jaccard `shared / (shared + 2 * own)`.
fn pair(shared: u64, own: u64, salt: u64) -> (Vec<u64>, Vec<u64>) {
    let h = |v: u64| v.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt;
    let common: Vec<u64> = (0..shared).map(h).collect();
    let mut a: Vec<u64> = common
        .iter()
        .copied()
        .chain((0..own).map(|i| h(1 << 40 | i)))
        .collect();
    let mut b: Vec<u64> = common
        .into_iter()
        .chain((0..own).map(|i| h(2 << 40 | i)))
        .collect();
    a.sort_unstable();
    b.sort_unstable();
    (a, b)
}

/// The fraction of planted pairs that share a band matches
/// `1 - (1 - s^8)^14` within four standard errors.
#[test]
fn band_collisions_follow_the_theoretical_curve() {
    const TRIALS: u64 = 600;
    for (shared, own, s) in [
        (200, 100, 0.5),
        (280, 60, 0.7),
        (300, 50, 0.75),
        (320, 40, 0.8),
        (360, 20, 0.9),
    ] {
        let (mut sig_a, mut sig_b, mut keys_a, mut keys_b) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut hits = 0;
        let mut expected = 0.0;
        for trial in 0..TRIALS {
            let minhash = MinHash::new(n(5), n(14), n(8), trial);
            expected = minhash.collision_probability(s);
            let (a, b) = pair(shared, own, trial.wrapping_mul(31));
            assert!((jaccard(&a, &b) - s).abs() < 1e-12);
            minhash.signature(&a, &mut sig_a);
            minhash.signature(&b, &mut sig_b);
            minhash.band_keys(&sig_a, &mut keys_a);
            minhash.band_keys(&sig_b, &mut keys_b);
            hits += u64::from(keys_a.iter().zip(&keys_b).any(|(x, y)| x == y));
        }
        let rate = hits as f64 / TRIALS as f64;
        let error = (expected * (1.0 - expected) / TRIALS as f64)
            .sqrt()
            .max(1e-3);
        assert!(
            (rate - expected).abs() <= 4.0 * error,
            "s = {s}: measured {rate:.4}, theory {expected:.4}"
        );
    }
}

proptest! {
    #[test]
    fn jaccard_matches_set_model(a in prop::collection::btree_set(0_u64..40, 0..30), b in prop::collection::btree_set(0_u64..40, 0..30)) {
        let union = a.union(&b).count();
        let expected = if union == 0 { 1.0 } else { a.intersection(&b).count() as f64 / union as f64 };
        let (a, b): (Vec<u64>, Vec<u64>) = (a.into_iter().collect(), b.into_iter().collect());
        prop_assert_eq!(jaccard(&a, &b), expected);
    }

    #[test]
    fn signature_estimates_jaccard(a in prop::collection::btree_set(0_u64..300, 1..200), b in prop::collection::btree_set(0_u64..300, 1..200), seed: u64) {
        let minhash = MinHash::new(n(5), n(14), n(8), seed);
        let hash = |s: &BTreeSet<u64>| -> Vec<u64> {
            let mut v: Vec<u64> = s.iter().map(|x| x.wrapping_mul(0xD6E8_FEB8_6659_FD93)).collect();
            v.sort_unstable();
            v
        };
        let (a, b) = (hash(&a), hash(&b));
        let (mut sa, mut sb) = (Vec::new(), Vec::new());
        minhash.signature(&a, &mut sa);
        minhash.signature(&b, &mut sb);
        let estimate = sa.iter().zip(&sb).filter(|(x, y)| x == y).count() as f64 / sa.len() as f64;
        // 112 hashes: standard error at most 0.047; allow over 6 of them.
        prop_assert!((estimate - jaccard(&a, &b)).abs() < 0.3, "estimate {} exact {}", estimate, jaccard(&a, &b));
    }

    /// Model: sets as explicit groups, merged by relabelling.
    #[test]
    fn union_find_matches_relabel_model(size in 1_usize..30, unions in prop::collection::vec((0_u32..30, 0_u32..30), 0..40)) {
        let mut uf = UnionFind::new(size);
        let mut label: Vec<usize> = (0..size).collect();
        for (a, b) in unions {
            let (a, b) = (a % size as u32, b % size as u32);
            uf.union(a, b);
            let (from, to) = (label[a as usize], label[b as usize]);
            for l in &mut label {
                if *l == from {
                    *l = to;
                }
            }
        }
        for x in 0..size {
            let smallest = (0..size).find(|&y| label[y] == label[x]).unwrap();
            prop_assert_eq!(uf.find(x as u32) as usize, smallest);
        }
        let roots: HashSet<u32> = (0..size as u32).map(|x| uf.find(x)).collect();
        let groups: HashSet<usize> = label.iter().copied().collect();
        prop_assert_eq!(roots.len(), groups.len());
    }
}
