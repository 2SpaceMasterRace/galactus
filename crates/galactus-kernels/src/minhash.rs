//! MinHash signatures, LSH band keys, exact Jaccard and union-find for
//! near-duplicate detection, following FineWeb's datatrove pipeline.
//!
//! Per document: normalize the text, hash every word n-gram (a *shingle*)
//! with xxh64, keep the sorted distinct hashes, take 112 minimums under seeded
//! hash functions, and hash each band of 8 minimums into one key. Two
//! documents with Jaccard similarity `s` share at least one of 14 band keys
//! with probability `1 - (1 - s^8)^14`: 5.3% at s = 0.5, 56% at 0.7, 77% at
//! 0.75, 92% at 0.8 and 99.96% at 0.9.

use std::num::NonZeroUsize;

use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use xxhash_rust::xxh3::xxh3_64;
use xxhash_rust::xxh64::xxh64;

/// Characters datatrove replaces with a space, from `PUNCTUATION` in
/// `datatrove/utils/text.py`, plus the ASCII control ranges it appends.
const PUNCTUATION: &str =
    "!/—”:％１<&(、━\\【#%「」，】；+^]~“《„';’{|∶´[=-`*．（–？！：$～«>,><》)?）。…@_.\"}►»";

/// ASCII bytes in `PUNCTUATION` or the control ranges, as a bitmap.
const ASCII_PUNCTUATION: u128 = {
    let mut bits = 0_u128;
    let mut c = 0;
    while c < 128 {
        if c < 9 || (c >= 11 && c < 32) || c == 127 {
            bits |= 1 << c;
        }
        c += 1;
    }
    let bytes = PUNCTUATION.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] < 128 {
            bits |= 1 << bytes[i];
        }
        i += 1;
    }
    bits
};

pub(crate) fn is_punctuation(c: char) -> bool {
    match u32::from(c) {
        ascii @ 0..128 => ASCII_PUNCTUATION & (1 << ascii) != 0,
        128..160 => true,
        _ => PUNCTUATION.contains(c),
    }
}

pub(crate) fn is_decimal(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_digit()
    } else {
        c.general_category() == GeneralCategory::DecimalNumber
    }
}

/// Separators that join two digit runs into one number.
pub(crate) fn is_decimal_separator(c: char) -> bool {
    matches!(c, '.' | ',' | '،' | '٫' | '⎖' | '⎗' | '⎘')
}

/// Normalize `text` into `out` as datatrove's `simplify_text` does with its
/// defaults, so that shingles ignore case, digits, punctuation, spacing and
/// accents.
///
/// In order: lowercase; replace each number (a digit run, optionally with
/// one decimal separator and a second run) with `0`; replace punctuation
/// with spaces; collapse whitespace; decompose (NFD) and drop nonspacing
/// marks. Words come out separated by exactly one space.
///
/// ```
/// let mut out = String::new();
/// galactus_kernels::normalize("Café: 3.14 €, Ünïcode!\n\tDone", &mut out);
/// assert_eq!(out, "cafe 0 € unicode done");
/// ```
pub fn normalize(text: &str, out: &mut String) {
    out.clear();
    let lower = text.to_lowercase();
    let mut spaced = String::with_capacity(lower.len());
    let mut chars = lower.chars().peekable();
    while let Some(c) = chars.next() {
        if is_decimal(c) {
            while chars.next_if(|&c| is_decimal(c)).is_some() {}
            // One separator followed by digits continues the number.
            let mut ahead = chars.clone();
            if ahead.next().is_some_and(is_decimal_separator)
                && ahead.peek().is_some_and(|&c| is_decimal(c))
            {
                chars = ahead;
                while chars.next_if(|&c| is_decimal(c)).is_some() {}
            }
            spaced.push('0');
        } else if is_punctuation(c) {
            spaced.push(' ');
        } else {
            spaced.push(c);
        }
    }
    for word in spaced.split_whitespace() {
        let start = out.len();
        if start > 0 {
            out.push(' ');
        }
        if word.is_ascii() {
            out.push_str(word);
        } else {
            out.extend(
                word.nfd()
                    .filter(|c| c.general_category() != GeneralCategory::NonspacingMark),
            );
        }
        // A word made only of marks vanishes, as the tokenizer would drop it.
        if out.len() == start + usize::from(start > 0) {
            out.truncate(start);
        }
    }
}

/// Seeded MinHash and LSH banding.
#[derive(Clone, Debug)]
pub struct MinHash {
    shingle_words: usize,
    bands: usize,
    rows: usize,
    /// Odd multipliers and offsets, one pair per hash function.
    params: Vec<(u64, u64)>,
}

impl MinHash {
    /// `bands × rows` hash functions drawn from `seed`.
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    /// let n = |v| NonZeroUsize::new(v).unwrap();
    /// let minhash = galactus_kernels::MinHash::new(n(5), n(14), n(8), 1);
    /// assert!((minhash.collision_probability(0.8) - 0.9235).abs() < 0.0001);
    /// ```
    pub fn new(
        shingle_words: NonZeroUsize,
        bands: NonZeroUsize,
        rows: NonZeroUsize,
        seed: u64,
    ) -> Self {
        let mut state = seed;
        let params = (0..bands.get() * rows.get())
            .map(|_| (splitmix64(&mut state) | 1, splitmix64(&mut state)))
            .collect();
        Self {
            shingle_words: shingle_words.get(),
            bands: bands.get(),
            rows: rows.get(),
            params,
        }
    }

    /// Number of bands, and so of keys per document.
    pub fn bands(&self) -> usize {
        self.bands
    }

    /// Hash functions per signature.
    pub fn hashes(&self) -> usize {
        self.params.len()
    }

    /// Probability that two documents with Jaccard similarity `s` share a band key.
    pub fn collision_probability(&self, s: f64) -> f64 {
        let rows = i32::try_from(self.rows).unwrap_or(i32::MAX);
        let bands = i32::try_from(self.bands).unwrap_or(i32::MAX);
        1.0 - (1.0 - s.powi(rows)).powi(bands)
    }

    /// The sorted, distinct shingle hashes of `text`: xxh64 (seed 0) of each
    /// run of `shingle_words` normalized words joined by single spaces.
    /// Texts with fewer words have no shingles. `normalized` is scratch space.
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    /// let n = |v| NonZeroUsize::new(v).unwrap();
    /// let minhash = galactus_kernels::MinHash::new(n(2), n(1), n(1), 1);
    /// let (mut scratch, mut out) = (String::new(), Vec::new());
    /// minhash.shingles("A b, a B. a b", &mut scratch, &mut out);
    /// assert_eq!(out.len(), 2); // "a b" and "b a"
    /// minhash.shingles("one", &mut scratch, &mut out);
    /// assert!(out.is_empty());
    /// ```
    pub fn shingles(&self, text: &str, normalized: &mut String, out: &mut Vec<u64>) {
        out.clear();
        normalize(text, normalized);
        let starts: Vec<usize> = std::iter::once(0)
            .chain(normalized.match_indices(' ').map(|(i, _)| i + 1))
            .collect();
        if normalized.is_empty() || starts.len() < self.shingle_words {
            return;
        }
        for first in 0..=starts.len() - self.shingle_words {
            let end = starts
                .get(first + self.shingle_words)
                .map_or(normalized.len(), |next| next - 1);
            out.push(xxh64(&normalized.as_bytes()[starts[first]..end], 0));
        }
        out.sort_unstable();
        out.dedup();
    }

    /// The minimum of each hash function over `shingles`, which must be nonempty.
    ///
    /// Each function is multiply-shift, `(a·x + b) mod 2^64 >> 32` with odd
    /// `a`, a 2-universal family. Datatrove uses `(a·x + b) mod (2^61 − 1)`;
    /// both estimate Jaccard the same way, and this one is a single 64-bit
    /// multiply per hash.
    pub fn signature(&self, shingles: &[u64], out: &mut Vec<u32>) {
        debug_assert!(!shingles.is_empty());
        out.clear();
        out.resize(self.params.len(), u32::MAX);
        for &x in shingles {
            for (min, &(a, b)) in out.iter_mut().zip(&self.params) {
                *min = (*min).min(high_bits(a.wrapping_mul(x).wrapping_add(b)));
            }
        }
    }

    /// One key per band: xxh3 of that band's `rows` minimums.
    pub fn band_keys(&self, signature: &[u32], out: &mut Vec<u64>) {
        out.clear();
        let mut bytes = Vec::with_capacity(self.rows * 4);
        for band in signature.chunks_exact(self.rows) {
            bytes.clear();
            bytes.extend(band.iter().flat_map(|v| v.to_le_bytes()));
            out.push(xxh3_64(&bytes));
        }
    }
}

/// The upper 32 bits.
fn high_bits(value: u64) -> u32 {
    // The shift leaves at most 32 significant bits.
    u32::try_from(value >> 32).unwrap_or(u32::MAX)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Jaccard similarity of two sorted, distinct sets: `|a ∩ b| / |a ∪ b|`.
/// Two empty sets have similarity 1.
///
/// ```
/// assert_eq!(galactus_kernels::jaccard(&[1, 2, 3], &[2, 3, 4]), 0.5);
/// ```
pub fn jaccard<T: Ord>(a: &[T], b: &[T]) -> f64 {
    let (mut i, mut j, mut shared) = (0, 0, 0_usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - shared;
    if union == 0 {
        1.0
    } else {
        shared as f64 / union as f64
    }
}

/// Disjoint sets over `0..n`. Each set's root is its smallest member, so the
/// result does not depend on the order of unions.
#[derive(Clone, Debug)]
pub struct UnionFind {
    parent: Vec<u32>,
}

impl UnionFind {
    /// `n` singleton sets.
    ///
    /// # Panics
    ///
    /// If `n` exceeds `u32::MAX`.
    pub fn new(n: usize) -> Self {
        let n = u32::try_from(n).expect("union-find holds at most u32::MAX elements");
        Self {
            parent: (0..n).collect(),
        }
    }

    /// The smallest member of `x`'s set.
    pub fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let grandparent = self.parent[self.parent[x as usize] as usize];
            self.parent[x as usize] = grandparent;
            x = grandparent;
        }
        x
    }

    /// Merge the sets of `a` and `b`.
    pub fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        let (low, high) = (a.min(b), a.max(b));
        self.parent[high as usize] = low;
    }
}
