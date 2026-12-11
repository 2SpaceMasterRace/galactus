//! Find benchmark text inside training documents by exact word n-gram overlap
//! (GPT-3 Appendix C, Llama 3 §5.1.4).
//!
//! Benchmark records and documents are split into the same normalized words,
//! every run of `n` words is hashed, and a document matches a record when
//! they share a hash. Matches are reported as byte spans of the original
//! document, merged per record.
//!
//! Normalization is R3's (lowercase, punctuation to spaces, accents
//! stripped) with one change: digits are kept as written. Turning every
//! number into `0`, as datatrove does for MinHash, made unrelated numeric
//! tables collide: on 590,913 raw Common Crawl documents at n = 8 it matched
//! 21,616 documents instead of 2,162. N-grams without a letter are skipped
//! for the same reason.

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::num::NonZeroUsize;
use std::ops::Range;

use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use xxhash_rust::xxh3::xxh3_64;

use crate::minhash::{is_decimal, is_decimal_separator, is_punctuation};

/// One normalized word and where it came from.
#[derive(Clone, Copy, Debug)]
struct Word {
    /// Bytes of the word in [`Words::normalized`].
    normalized: (usize, usize),
    /// Bytes of the word in the source text.
    source: (usize, usize),
}

/// A text split into normalized words, with each word's source byte span.
///
/// Reuse one value across texts to keep its buffers.
#[derive(Clone, Debug, Default)]
pub struct Words {
    normalized: String,
    words: Vec<Word>,
    /// `letters[i]` counts words before `i` that contain a letter, so a run
    /// `i..j` has one exactly when `letters[j] > letters[i]`.
    letters: Vec<u32>,
    word: String,
}

impl Words {
    /// Split `text`, replacing the previous contents.
    ///
    /// A word is a maximal run of characters that are neither whitespace nor
    /// punctuation, lowercased and stripped of accents. A number (a digit
    /// run, optionally one decimal separator and a second run) is a word of
    /// its own, kept as written.
    ///
    /// ```
    /// let mut words = galactus_kernels::Words::default();
    /// words.split("Café: 3.14 €, x2!");
    /// assert_eq!(words.normalized(), "cafe 3.14 € x 2");
    /// assert_eq!(words.source(0), 0..5);
    /// ```
    pub fn split(&mut self, text: &str) {
        self.normalized.clear();
        self.words.clear();
        self.letters.clear();
        self.letters.push(0);
        self.word.clear();
        let mut start = 0;
        let mut chars = text.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if is_decimal(c) {
                self.push(start..at);
                let mut end = at + c.len_utf8();
                while let Some((i, d)) = chars.next_if(|&(_, d)| is_decimal(d)) {
                    end = i + d.len_utf8();
                }
                // One separator followed by digits continues the number.
                let mut ahead = chars.clone();
                if ahead.next().is_some_and(|(_, s)| is_decimal_separator(s))
                    && ahead.peek().is_some_and(|&(_, d)| is_decimal(d))
                {
                    chars = ahead;
                    while let Some((i, d)) = chars.next_if(|&(_, d)| is_decimal(d)) {
                        end = i + d.len_utf8();
                    }
                }
                self.word.push_str(&text[at..end]);
                self.push(at..end);
                start = end;
            } else if c.is_whitespace() || is_punctuation(c) {
                self.push(start..at);
                start = at + c.len_utf8();
            } else {
                self.word.extend(c.to_lowercase());
            }
        }
        self.push(start..text.len());
    }

    /// End the current word, whose source bytes are `source`.
    fn push(&mut self, source: Range<usize>) {
        if self.word.is_empty() {
            return;
        }
        let separator = !self.normalized.is_empty();
        if separator {
            self.normalized.push(' ');
        }
        let begin = self.normalized.len();
        if self.word.is_ascii() {
            self.normalized.push_str(&self.word);
        } else {
            self.normalized.extend(
                self.word
                    .nfd()
                    .filter(|c| c.general_category() != GeneralCategory::NonspacingMark),
            );
        }
        self.word.clear();
        let end = self.normalized.len();
        if end == begin {
            // A word made only of marks vanishes, and so does its separator.
            self.normalized.truncate(begin - usize::from(separator));
            return;
        }
        let letter = self.normalized[begin..end].chars().any(char::is_alphabetic);
        let before = *self.letters.last().expect("letters starts with 0");
        self.letters.push(before + u32::from(letter));
        self.words.push(Word {
            normalized: (begin, end),
            source: (source.start, source.end),
        });
    }

    /// Number of words.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    /// True when the text had no words.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// The words, joined by single spaces.
    pub fn normalized(&self) -> &str {
        &self.normalized
    }

    /// Source bytes of word `index`.
    ///
    /// # Panics
    ///
    /// Panics if `index` is out of range.
    pub fn source(&self, index: usize) -> Range<usize> {
        let (start, end) = self.words[index].source;
        start..end
    }

    /// Hash of each `n`-word run that contains a letter, with its first word.
    fn ngrams(&self, n: usize) -> impl Iterator<Item = (usize, u64)> + '_ {
        let count = (self.words.len() + 1).saturating_sub(n);
        (0..count)
            .filter(move |&first| self.letters[first + n] > self.letters[first])
            .map(move |first| {
                let from = self.words[first].normalized.0;
                let to = self.words[first + n - 1].normalized.1;
                (first, xxh3_64(&self.normalized.as_bytes()[from..to]))
            })
    }
}

/// A benchmark record's text found in a document.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Match {
    /// Position of the record in the order given to [`NgramIndex::build`].
    pub record: u32,
    /// First byte of the span in the document.
    pub start: usize,
    /// One past the last byte of the span in the document.
    pub end: usize,
}

/// The index would hold more n-grams than allowed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexFull {
    /// Distinct (n-gram, record) pairs the records produce.
    pub ngrams: usize,
    /// The configured limit.
    pub limit: usize,
}

impl fmt::Display for IndexFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "benchmarks produce {} n-grams, more than the limit of {}",
            self.ngrams, self.limit
        )
    }
}

impl std::error::Error for IndexFull {}

/// Passes an xxh3 key through unchanged: it is already uniformly distributed.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 keys are hashed");
    }

    fn write_u64(&mut self, key: u64) {
        self.0 = key;
    }
}

/// Every `n`-word run of a set of benchmark records, for lookup in documents.
///
/// Runs never cross records. Hashes are 64-bit and not checked against the
/// words: at 20 million n-grams and 10^9 document n-grams, the expected
/// number of false matches is 2×10^16 / 1.8×10^19 ≈ 0.001.
///
/// Memory: a table entry of 16 bytes per distinct n-gram (about 18 with
/// load factor) plus 4 bytes per (n-gram, record) pair; building briefly
/// holds 16 bytes per pair more.
#[derive(Clone, Debug)]
pub struct NgramIndex {
    n: usize,
    /// N-gram hash → `postings[start..start + len]`.
    table: HashMap<u64, (u32, u32), BuildHasherDefault<KeyHasher>>,
    postings: Vec<u32>,
    /// One flag per record: true when it has no `n`-word run with a letter.
    empty: Vec<bool>,
}

impl NgramIndex {
    /// Index every `n`-word run with a letter in each record.
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    /// use galactus_kernels::{Match, NgramIndex, Words};
    ///
    /// let records = ["What is the capital of France? Paris", "Too short"];
    /// let index = NgramIndex::build(NonZeroUsize::new(3).unwrap(), records, 100).unwrap();
    /// assert_eq!(index.empty_records(), 1);
    /// let text = "Quiz: what is the capital of France?";
    /// let mut matches = Vec::new();
    /// index.find(text, &mut Words::default(), &mut matches);
    /// assert_eq!(matches, [Match { record: 0, start: 6, end: 35 }]);
    /// assert_eq!(&text[6..35], "what is the capital of France");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`IndexFull`] when the records produce more than `limit`
    /// distinct (n-gram, record) pairs.
    ///
    /// # Panics
    ///
    /// Panics on more than `u32::MAX` records or pairs.
    pub fn build<'a>(
        n: NonZeroUsize,
        records: impl IntoIterator<Item = &'a str>,
        limit: usize,
    ) -> Result<Self, IndexFull> {
        let n = n.get();
        let mut words = Words::default();
        let mut pairs: Vec<(u64, u32)> = Vec::new();
        let mut empty = Vec::new();
        for text in records {
            let record = u32::try_from(empty.len()).expect("at most u32::MAX records");
            words.split(text);
            let before = pairs.len();
            pairs.extend(words.ngrams(n).map(|(_, hash)| (hash, record)));
            // A record repeating an n-gram counts it once.
            pairs[before..].sort_unstable();
            let mut kept = before;
            for i in before..pairs.len() {
                if kept == before || pairs[kept - 1] != pairs[i] {
                    pairs[kept] = pairs[i];
                    kept += 1;
                }
            }
            pairs.truncate(kept);
            empty.push(kept == before);
            if pairs.len() > limit {
                return Err(IndexFull {
                    ngrams: pairs.len(),
                    limit,
                });
            }
        }
        pairs.sort_unstable();
        let mut table = HashMap::with_capacity_and_hasher(pairs.len(), Default::default());
        let mut postings = Vec::with_capacity(pairs.len());
        for group in pairs.chunk_by(|a, b| a.0 == b.0) {
            let start = u32::try_from(postings.len()).expect("at most u32::MAX pairs");
            postings.extend(group.iter().map(|&(_, record)| record));
            let len = u32::try_from(group.len()).expect("at most u32::MAX pairs");
            table.insert(group[0].0, (start, len));
        }
        table.shrink_to_fit();
        Ok(Self {
            n,
            table,
            postings,
            empty,
        })
    }

    /// Records indexed.
    pub fn records(&self) -> usize {
        self.empty.len()
    }

    /// Records with no `n`-word run containing a letter; they never match.
    pub fn empty_records(&self) -> usize {
        self.empty.iter().filter(|&&empty| empty).count()
    }

    /// Whether `record` has no `n`-word run containing a letter.
    ///
    /// # Panics
    ///
    /// Panics if `record` is out of range.
    pub fn record_is_empty(&self, record: u32) -> bool {
        self.empty[record as usize]
    }

    /// Distinct (n-gram, record) pairs held.
    pub fn ngrams(&self) -> usize {
        self.postings.len()
    }

    /// Words per n-gram.
    pub fn n(&self) -> usize {
        self.n
    }

    /// Replace `out` with the records found in `text`, sorted by record then
    /// start. Overlapping or touching spans of one record are merged.
    pub fn find(&self, text: &str, words: &mut Words, out: &mut Vec<Match>) {
        out.clear();
        words.split(text);
        for (first, hash) in words.ngrams(self.n) {
            let Some(&(start, len)) = self.table.get(&hash) else {
                continue;
            };
            let span = words.words[first].source.0..words.words[first + self.n - 1].source.1;
            let postings = &self.postings[start as usize..(start + len) as usize];
            out.extend(postings.iter().map(|&record| Match {
                record,
                start: span.start,
                end: span.end,
            }));
        }
        out.sort_unstable();
        let mut kept = 0;
        for i in 0..out.len() {
            let next = out[i];
            match out[..kept].last_mut() {
                Some(last) if last.record == next.record && next.start <= last.end => {
                    last.end = last.end.max(next.end);
                }
                _ => {
                    out[kept] = next;
                    kept += 1;
                }
            }
        }
        out.truncate(kept);
    }
}
