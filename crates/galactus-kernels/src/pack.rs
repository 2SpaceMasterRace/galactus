//! Packing documents into fixed-length training sequences (R7).
//!
//! Every document is followed by one end-of-text token, and that token is
//! part of the document: a document of `n` tokens occupies `n + 1`. A
//! document longer than the sequence length `L` is cut from its start into
//! pieces of exactly `L` and a shorter remainder (Ding et al. 2024, *Fewer
//! Truncations Improve Language Modeling*); see [`pieces`]. Each full piece
//! is a sequence of its own, and the remainder packs like any document.
//!
//! Four packers place pieces into sequences:
//!
//! - [`BestFit`] reads documents in input order and keeps at most `K`
//!   sequences open. A piece goes into the open sequence with the least room
//!   it fits in; when none fits and `K` are open, the fullest is emitted
//!   first. Memory is `K × L` tokens whatever the corpus size. On the R5
//!   Common Crawl survivors at `L = 4096`, `K = 256` used 0.43% more
//!   sequences than the minimum `⌈tokens / L⌉`.
//! - [`plan_decreasing`] with [`Fit::Best`] or [`Fit::First`] is Ding's
//!   Best-Fit-Decreasing, or First-Fit-Decreasing: every piece is known and
//!   sorted, longest first, before any is placed. It reached the minimum on
//!   the same data, but the caller must hold every token until the plan is
//!   filled.
//! - [`Chunk`] concatenates documents and cuts every `L` tokens: no padding,
//!   but documents are cut wherever a boundary falls.
//!
//! Sequences hold only valid tokens; the writer pads them to `L`. Spans tile
//! each sequence from offset 0 in placement order, and every token of every
//! document, its end-of-text token included, is in exactly one span.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::{NonZeroU32, NonZeroUsize};
use std::ops::Range;

/// A contiguous run of one document's tokens inside a sequence. Offsets are
/// zero-based and half-open, in tokens, and count the end-of-text token as
/// the document's last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span<D> {
    /// The document, as the caller identified it.
    pub doc: D,
    /// The document's length, its end-of-text token included.
    pub doc_tokens: u32,
    /// Where the span starts in the document.
    pub doc_offset: u32,
    /// Where the span starts in the sequence.
    pub seq_offset: u32,
    /// Tokens in the span.
    pub len: u32,
}

/// One packed sequence: its valid tokens and the spans that cover them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence<D> {
    /// Valid tokens, at most the sequence length; the writer adds padding.
    pub tokens: Vec<u32>,
    /// Spans in sequence order, tiling `0..tokens.len()`.
    pub spans: Vec<Span<D>>,
}

impl<D> Sequence<D> {
    fn new() -> Self {
        Self {
            tokens: Vec::new(),
            spans: Vec::new(),
        }
    }

    /// Append tokens `range` of a document (end-of-text included) as a span.
    fn extend(&mut self, doc: D, tokens: &[u32], eos: u32, range: Range<u32>) {
        let doc_tokens = doc_len(tokens);
        let seq_offset = len_u32(&self.tokens);
        let text_end = range.end.min(doc_tokens - 1);
        if range.start < text_end {
            self.tokens
                .extend_from_slice(&tokens[range.start as usize..text_end as usize]);
        }
        if range.end == doc_tokens {
            self.tokens.push(eos);
        }
        self.spans.push(Span {
            doc,
            doc_tokens,
            doc_offset: range.start,
            seq_offset,
            len: range.end - range.start,
        });
    }
}

/// A document whose tokens and end-of-text token do not fit in `u32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong {
    /// The document's token count, without end-of-text.
    pub tokens: usize,
}

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a document of {} tokens is too long to pack; at most {} fit",
            self.tokens,
            u32::MAX - 1
        )
    }
}

impl std::error::Error for TooLong {}

/// A document's length with its end-of-text token, or [`TooLong`].
///
/// ```
/// use galactus_kernels::pack::document_tokens;
///
/// assert_eq!(document_tokens(&[]), Ok(1));
/// assert_eq!(document_tokens(&[7, 8]), Ok(3));
/// ```
///
/// # Errors
///
/// [`TooLong`] when `tokens.len() + 1` exceeds `u32::MAX`.
pub fn document_tokens(tokens: &[u32]) -> Result<u32, TooLong> {
    u32::try_from(tokens.len())
        .ok()
        .and_then(|len| len.checked_add(1))
        .ok_or(TooLong {
            tokens: tokens.len(),
        })
}

/// Length of a document already checked by [`document_tokens`].
fn doc_len(tokens: &[u32]) -> u32 {
    document_tokens(tokens).expect("checked before packing")
}

fn len_u32(tokens: &[u32]) -> u32 {
    u32::try_from(tokens.len()).expect("a sequence holds at most u32::MAX tokens")
}

/// The pieces a document of `total` tokens (end-of-text included) is cut
/// into: full pieces of `seq_len` from the start, then the remainder if any.
///
/// ```
/// use std::num::NonZeroU32;
/// use galactus_kernels::pack::pieces;
///
/// let l = NonZeroU32::new(4).unwrap();
/// assert_eq!(pieces(3, l).collect::<Vec<_>>(), [0..3]);
/// assert_eq!(pieces(4, l).collect::<Vec<_>>(), [0..4]);
/// // A document one token longer than L, plus end-of-text: split once.
/// assert_eq!(pieces(6, l).collect::<Vec<_>>(), [0..4, 4..6]);
/// assert_eq!(pieces(8, l).collect::<Vec<_>>(), [0..4, 4..8]);
/// ```
pub fn pieces(total: u32, seq_len: NonZeroU32) -> impl Iterator<Item = Range<u32>> {
    let l = seq_len.get();
    (0..total.div_ceil(l)).map(move |k| k * l..total.min(k * l + l))
}

/// Online best-fit with at most `K` open sequences.
///
/// ```
/// use std::num::{NonZeroU32, NonZeroUsize};
/// use galactus_kernels::pack::BestFit;
///
/// let eos = 0;
/// let mut packer = BestFit::new(NonZeroU32::new(4).unwrap(), eos, NonZeroUsize::new(2).unwrap());
/// let mut out = Vec::new();
/// packer.push("a", &[1, 1], &mut out).unwrap(); // 3 tokens with end-of-text
/// packer.push("b", &[2], &mut out).unwrap(); // 2 tokens: does not fit in "a"'s sequence
/// packer.push("c", &[], &mut out).unwrap(); // 1 token: fills "a"'s sequence
/// assert_eq!(out.len(), 1);
/// assert_eq!(out[0].tokens, [1, 1, 0, 0]);
/// packer.finish(&mut out);
/// assert_eq!(out[1].tokens, [2, 0]);
/// ```
#[derive(Debug)]
pub struct BestFit<D> {
    seq_len: NonZeroU32,
    eos: u32,
    limit: NonZeroUsize,
    /// Open sequences by (room left, opening order): the first entry with
    /// room for a piece is the best fit, and the first entry overall is the
    /// fullest sequence, oldest among equals.
    by_room: BTreeSet<(u32, u64)>,
    open: BTreeMap<u64, Sequence<D>>,
    next_id: u64,
    max_open: usize,
}

impl<D: Clone> BestFit<D> {
    /// A packer for sequences of `seq_len` tokens holding at most `open`
    /// partly filled sequences.
    pub fn new(seq_len: NonZeroU32, eos: u32, open: NonZeroUsize) -> Self {
        Self {
            seq_len,
            eos,
            limit: open,
            by_room: BTreeSet::new(),
            open: BTreeMap::new(),
            next_id: 0,
            max_open: 0,
        }
    }

    /// Place one document, appending every sequence it completes to `out`.
    ///
    /// # Errors
    ///
    /// [`TooLong`] when the document cannot be counted in `u32`; nothing is
    /// placed.
    pub fn push(
        &mut self,
        doc: D,
        tokens: &[u32],
        out: &mut Vec<Sequence<D>>,
    ) -> Result<(), TooLong> {
        let total = document_tokens(tokens)?;
        let l = self.seq_len.get();
        for range in pieces(total, self.seq_len) {
            let len = range.end - range.start;
            if len == l {
                let mut sequence = Sequence::new();
                sequence.extend(doc.clone(), tokens, self.eos, range);
                out.push(sequence);
                continue;
            }
            let fit = self.by_room.range((len, 0)..).next().copied();
            let (room, id) = match fit {
                Some(key) => {
                    self.by_room.remove(&key);
                    key
                }
                None => {
                    if self.open.len() == self.limit.get() {
                        let (_, fullest) = self.by_room.pop_first().expect("open is nonempty");
                        out.push(self.open.remove(&fullest).expect("indexed"));
                    }
                    let id = self.next_id;
                    self.next_id += 1;
                    self.open.insert(id, Sequence::new());
                    (l, id)
                }
            };
            let sequence = self.open.get_mut(&id).expect("indexed");
            sequence.extend(doc.clone(), tokens, self.eos, range);
            let room = room - len;
            if room == 0 {
                out.push(self.open.remove(&id).expect("indexed"));
            } else {
                self.by_room.insert((room, id));
            }
            self.max_open = self.max_open.max(self.open.len());
        }
        Ok(())
    }

    /// The most sequences that were open at once.
    pub fn max_open(&self) -> usize {
        self.max_open
    }

    /// Emit every open sequence, in the order they were opened.
    pub fn finish(self, out: &mut Vec<Sequence<D>>) {
        out.extend(self.open.into_values());
    }
}

/// Concatenate documents and cut every `L` tokens.
///
/// ```
/// use std::num::NonZeroU32;
/// use galactus_kernels::pack::Chunk;
///
/// let mut packer = Chunk::new(NonZeroU32::new(4).unwrap(), 0);
/// let mut out = Vec::new();
/// packer.push("a", &[1, 1], &mut out).unwrap();
/// packer.push("b", &[2, 2], &mut out).unwrap();
/// packer.finish(&mut out);
/// assert_eq!(out[0].tokens, [1, 1, 0, 2]);
/// assert_eq!(out[1].tokens, [2, 0]);
/// ```
#[derive(Debug)]
pub struct Chunk<D> {
    seq_len: NonZeroU32,
    eos: u32,
    current: Sequence<D>,
}

impl<D: Clone> Chunk<D> {
    /// A packer for sequences of `seq_len` tokens.
    pub fn new(seq_len: NonZeroU32, eos: u32) -> Self {
        Self {
            seq_len,
            eos,
            current: Sequence::new(),
        }
    }

    /// Append one document, emitting every sequence it fills to `out`.
    ///
    /// # Errors
    ///
    /// [`TooLong`] when the document cannot be counted in `u32`; nothing is
    /// appended.
    pub fn push(
        &mut self,
        doc: D,
        tokens: &[u32],
        out: &mut Vec<Sequence<D>>,
    ) -> Result<(), TooLong> {
        let total = document_tokens(tokens)?;
        let l = self.seq_len.get();
        let mut start = 0;
        while start < total {
            let room = l - len_u32(&self.current.tokens);
            let end = total.min(start + room);
            self.current
                .extend(doc.clone(), tokens, self.eos, start..end);
            start = end;
            if len_u32(&self.current.tokens) == l {
                out.push(std::mem::replace(&mut self.current, Sequence::new()));
            }
        }
        Ok(())
    }

    /// Emit the last, partly filled sequence if there is one.
    pub fn finish(self, out: &mut Vec<Sequence<D>>) {
        if !self.current.tokens.is_empty() {
            out.push(self.current);
        }
    }
}

/// How [`plan_decreasing`] chooses among sequences a piece fits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The one with the least room left; the oldest among equals.
    Best,
    /// The oldest.
    First,
}

/// Where one piece of a document goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Index into the `totals` given to [`plan_decreasing`].
    pub doc: usize,
    /// Tokens of the document, end-of-text included.
    pub range: Range<u32>,
}

/// Best- or First-Fit-Decreasing over all pieces of documents whose lengths,
/// end-of-text included, are `totals`. Returns the pieces of each sequence in
/// placement order; sequences are in the order they were opened.
///
/// Pieces are placed longest first; ties go by document, then offset, so the
/// plan depends only on `totals`. Full pieces of `seq_len` sort first and
/// each fills a sequence of its own.
///
/// ```
/// use std::num::NonZeroU32;
/// use galactus_kernels::pack::{Fit, plan_decreasing};
///
/// let l = NonZeroU32::new(10).unwrap();
/// // Input order would need three sequences; sorted, 6+4 and 5+5 tile two.
/// let plan = plan_decreasing(&[5, 6, 5, 4], l, Fit::Best);
/// let docs: Vec<Vec<usize>> = plan.iter().map(|s| s.iter().map(|p| p.doc).collect()).collect();
/// assert_eq!(docs, [vec![1, 3], vec![0, 2]]);
/// ```
pub fn plan_decreasing(totals: &[u32], seq_len: NonZeroU32, fit: Fit) -> Vec<Vec<Piece>> {
    let mut items: Vec<Piece> = totals
        .iter()
        .enumerate()
        .flat_map(|(doc, &total)| pieces(total, seq_len).map(move |range| Piece { doc, range }))
        .collect();
    items.sort_by(|a, b| {
        let (la, lb) = (a.range.end - a.range.start, b.range.end - b.range.start);
        lb.cmp(&la)
            .then(a.doc.cmp(&b.doc))
            .then(a.range.start.cmp(&b.range.start))
    });
    let l = seq_len.get();
    let mut plan: Vec<Vec<Piece>> = Vec::new();
    match fit {
        Fit::Best => {
            let mut by_room: BTreeSet<(u32, usize)> = BTreeSet::new();
            for piece in items {
                let len = piece.range.end - piece.range.start;
                let (room, bin) = match by_room.range((len, 0)..).next().copied() {
                    Some(key) => {
                        by_room.remove(&key);
                        key
                    }
                    None => {
                        plan.push(Vec::new());
                        (l, plan.len() - 1)
                    }
                };
                plan[bin].push(piece);
                if room > len {
                    by_room.insert((room - len, bin));
                }
            }
        }
        Fit::First => {
            let mut rooms = MaxTree::new(items.len());
            for piece in items {
                let len = piece.range.end - piece.range.start;
                let bin = rooms.leftmost(len).unwrap_or_else(|| {
                    plan.push(Vec::new());
                    rooms.set(plan.len() - 1, l);
                    plan.len() - 1
                });
                plan[bin].push(piece);
                rooms.set(bin, rooms.get(bin) - len);
            }
        }
    }
    plan
}

/// The tokens and spans of one planned sequence. `doc(i)` gives the
/// identity and tokens of document `i`.
///
/// # Panics
///
/// When a piece lies outside its document, which a plan from
/// [`plan_decreasing`] over the same documents never does.
pub fn fill<'a, D>(
    pieces: &[Piece],
    eos: u32,
    mut doc: impl FnMut(usize) -> (D, &'a [u32]),
) -> Sequence<D> {
    let mut sequence = Sequence::new();
    for piece in pieces {
        let (id, tokens) = doc(piece.doc);
        sequence.extend(id, tokens, eos, piece.range.clone());
    }
    sequence
}

/// Room left per sequence, answering "first sequence with room ≥ x" in
/// `O(log n)`.
struct MaxTree {
    leaves: usize,
    nodes: Vec<u32>,
}

impl MaxTree {
    fn new(len: usize) -> Self {
        let leaves = len.max(1).next_power_of_two();
        Self {
            leaves,
            nodes: vec![0; 2 * leaves],
        }
    }

    fn get(&self, i: usize) -> u32 {
        self.nodes[self.leaves + i]
    }

    fn set(&mut self, i: usize, room: u32) {
        let mut node = self.leaves + i;
        self.nodes[node] = room;
        while node > 1 {
            node /= 2;
            self.nodes[node] = self.nodes[2 * node].max(self.nodes[2 * node + 1]);
        }
    }

    fn leftmost(&self, need: u32) -> Option<usize> {
        if self.nodes[1] < need {
            return None;
        }
        let mut node = 1;
        while node < self.leaves {
            node = if self.nodes[2 * node] >= need {
                2 * node
            } else {
                2 * node + 1
            };
        }
        Some(node - self.leaves)
    }
}
