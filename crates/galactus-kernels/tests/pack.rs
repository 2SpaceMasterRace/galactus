//! Packers against planted cases and against naive reference packers.
//!
//! The references place pieces with a linear scan over plain vectors, so a
//! mistake in the ordered-set or segment-tree bookkeeping shows up as a
//! different plan. Every packer must also cover each document token exactly
//! once and reassemble each document from its spans.

use std::num::{NonZeroU32, NonZeroUsize};

use galactus_kernels::pack::{
    BestFit, Chunk, Fit, Piece, Sequence, Span, document_tokens, fill, pieces, plan_decreasing,
};
use proptest::prelude::*;

const EOS: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
enum Strategy {
    BestFit(usize),
    Bfd,
    Ffd,
    Chunk,
}

/// Document `i` is `lens[i]` tokens, each `i * 1000 + position`, so a token
/// says where it came from.
fn corpus(lens: &[u32]) -> Vec<Vec<u32>> {
    lens.iter()
        .enumerate()
        .map(|(doc, &len)| (0..len).map(|t| doc as u32 * 1000 + t).collect())
        .collect()
}

fn pack(docs: &[Vec<u32>], l: u32, strategy: Strategy) -> Vec<Sequence<usize>> {
    let seq_len = NonZeroU32::new(l).unwrap();
    let mut out = Vec::new();
    match strategy {
        Strategy::BestFit(k) => {
            let mut packer = BestFit::new(seq_len, EOS, NonZeroUsize::new(k).unwrap());
            for (doc, tokens) in docs.iter().enumerate() {
                packer.push(doc, tokens, &mut out).unwrap();
            }
            assert!(packer.max_open() <= k);
            packer.finish(&mut out);
        }
        Strategy::Chunk => {
            let mut packer = Chunk::new(seq_len, EOS);
            for (doc, tokens) in docs.iter().enumerate() {
                packer.push(doc, tokens, &mut out).unwrap();
            }
            packer.finish(&mut out);
        }
        Strategy::Bfd | Strategy::Ffd => {
            let fit = if matches!(strategy, Strategy::Bfd) {
                Fit::Best
            } else {
                Fit::First
            };
            let totals: Vec<u32> = docs.iter().map(|d| document_tokens(d).unwrap()).collect();
            for planned in plan_decreasing(&totals, seq_len, fit) {
                out.push(fill(&planned, EOS, |i| (i, docs[i].as_slice())));
            }
        }
    }
    out
}

/// Every sequence is 1..=L valid tokens tiled by its spans, and every
/// document (end-of-text included) is reassembled exactly from its spans.
fn assert_covers(docs: &[Vec<u32>], l: u32, sequences: &[Sequence<usize>], label: &str) {
    let mut rebuilt: Vec<Vec<(u32, Vec<u32>)>> = vec![Vec::new(); docs.len()];
    for (s, sequence) in sequences.iter().enumerate() {
        let n = sequence.tokens.len() as u32;
        assert!(
            (1..=l).contains(&n),
            "{label}: sequence {s} has {n} valid tokens, L = {l}"
        );
        let mut at = 0;
        for span in &sequence.spans {
            assert_eq!(
                span.seq_offset, at,
                "{label}: sequence {s} spans leave a gap"
            );
            assert!(span.len > 0, "{label}: empty span in sequence {s}");
            let slice = &sequence.tokens[at as usize..(at + span.len) as usize];
            rebuilt[span.doc].push((span.doc_offset, slice.to_vec()));
            at += span.len;
        }
        assert_eq!(at, n, "{label}: spans of sequence {s} do not reach its end");
    }
    for (doc, mut parts) in rebuilt.into_iter().enumerate() {
        parts.sort_by_key(|&(offset, _)| offset);
        let mut expected = docs[doc].clone();
        expected.push(EOS);
        let mut at = 0;
        let mut joined = Vec::new();
        for (offset, part) in parts {
            assert_eq!(
                offset, at,
                "{label}: document {doc} has a gap or overlap at {at}"
            );
            at += part.len() as u32;
            joined.extend(part);
        }
        assert_eq!(
            joined, expected,
            "{label}: document {doc} does not reassemble"
        );
    }
}

/// The Ding rule: every document is cut exactly at multiples of L.
fn assert_ding_cuts(docs: &[Vec<u32>], l: u32, sequences: &[Sequence<usize>], label: &str) {
    let mut ranges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); docs.len()];
    for span in sequences.iter().flat_map(|s| &s.spans) {
        ranges[span.doc].push((span.doc_offset, span.doc_offset + span.len));
    }
    for (doc, mut got) in ranges.into_iter().enumerate() {
        got.sort_unstable();
        let total = docs[doc].len() as u32 + 1;
        let expected: Vec<(u32, u32)> = pieces(total, NonZeroU32::new(l).unwrap())
            .map(|r| (r.start, r.end))
            .collect();
        assert_eq!(
            got, expected,
            "{label}: document {doc} of {total} tokens cut wrong"
        );
    }
}

/// Sequence count, padding and split documents for planted inputs.
fn check(lens: &[u32], l: u32, strategy: Strategy, sequences: usize, padding: u32, split: usize) {
    let docs = corpus(lens);
    let label = format!("{strategy:?} L={l} lens={lens:?}");
    let out = pack(&docs, l, strategy);
    assert_covers(&docs, l, &out, &label);
    let got_padding: u32 = out.iter().map(|s| l - s.tokens.len() as u32).sum();
    let mut pieces_per_doc = vec![0usize; docs.len()];
    for span in out.iter().flat_map(|s| &s.spans) {
        pieces_per_doc[span.doc] += 1;
    }
    let got_split = pieces_per_doc.iter().filter(|&&n| n > 1).count();
    assert_eq!(
        (out.len(), got_padding, got_split),
        (sequences, padding, split),
        "{label}: expected (sequences, padding, split) = {:?}, got {:?}",
        (sequences, padding, split),
        (out.len(), got_padding, got_split),
    );
}

const ALL: [Strategy; 4] = [
    Strategy::BestFit(4),
    Strategy::Bfd,
    Strategy::Ffd,
    Strategy::Chunk,
];

#[test]
fn exact_tiles_have_no_padding() {
    for strategy in ALL {
        // Every document plus end-of-text is exactly L.
        check(&[7, 7, 7], 8, strategy, 3, 0, 0);
        // Pairs that sum to L: 3+5, 1+7.
        check(&[2, 4, 0, 6], 8, strategy, 2, 0, 0);
    }
    // Input order 5,6,5,4 in L=10 tiles only once sorted.
    check(&[4, 5, 4, 3], 10, Strategy::Bfd, 2, 0, 0);
    check(&[4, 5, 4, 3], 10, Strategy::Ffd, 2, 0, 0);
    check(&[4, 5, 4, 3], 10, Strategy::BestFit(1), 3, 10, 0);
}

#[test]
fn one_document_longer_than_l_splits_once() {
    // L + 1 tokens plus end-of-text: pieces of L and 2.
    for strategy in ALL {
        check(&[9], 8, strategy, 2, 6, 1);
    }
}

#[test]
fn a_multiple_of_l_leaves_end_of_text_alone() {
    // 2L tokens plus end-of-text: two full pieces and a lone end-of-text.
    let docs = corpus(&[16]);
    let out = pack(&docs, 8, Strategy::BestFit(4));
    assert_eq!(out.len(), 3);
    assert_eq!(out[2].tokens, [EOS]);
    assert_eq!(
        out[2].spans,
        [Span {
            doc: 0,
            doc_tokens: 17,
            doc_offset: 16,
            seq_offset: 0,
            len: 1
        }]
    );
}

#[test]
fn best_fit_emits_the_fullest_when_k_are_open() {
    // K = 2, L = 10: totals 6 and 5 open two; 8 fits neither, so the
    // fullest (6) is emitted and 8 opens a third.
    let docs = corpus(&[5, 4, 7]);
    let out = pack(&docs, 10, Strategy::BestFit(2));
    let order: Vec<Vec<usize>> = out
        .iter()
        .map(|s| s.spans.iter().map(|p| p.doc).collect())
        .collect();
    assert_eq!(order, [vec![0], vec![1], vec![2]]);
    assert_eq!(out[0].tokens.len(), 6);
}

#[test]
fn chunk_cuts_at_every_l() {
    check(&[5, 5, 5], 4, Strategy::Chunk, 5, 2, 3);
}

/// Reference online best-fit: a vector of open (room, sequence), scanned.
fn naive_best_fit(docs: &[Vec<u32>], l: u32, k: usize) -> Vec<Sequence<usize>> {
    let mut out = Vec::new();
    let mut open: Vec<(u32, Vec<Piece>)> = Vec::new();
    let to_seq = |planned: &[Piece]| fill(planned, EOS, |i| (i, docs[i].as_slice()));
    for (doc, tokens) in docs.iter().enumerate() {
        let total = tokens.len() as u32 + 1;
        for range in pieces(total, NonZeroU32::new(l).unwrap()) {
            let len = range.end - range.start;
            let piece = Piece { doc, range };
            if len == l {
                out.push(to_seq(&[piece]));
                continue;
            }
            // Tightest fit; the earliest opened among equal rooms.
            let best = open
                .iter()
                .enumerate()
                .filter(|(_, (room, _))| *room >= len)
                .min_by_key(|(i, (room, _))| (*room, *i))
                .map(|(i, _)| i);
            let i = match best {
                Some(i) => i,
                None => {
                    if open.len() == k {
                        let fullest = (0..open.len()).min_by_key(|&i| (open[i].0, i)).unwrap();
                        let (_, planned) = open.remove(fullest);
                        out.push(to_seq(&planned));
                    }
                    open.push((l, Vec::new()));
                    open.len() - 1
                }
            };
            open[i].0 -= len;
            open[i].1.push(piece);
            if open[i].0 == 0 {
                let (_, planned) = open.remove(i);
                out.push(to_seq(&planned));
            }
        }
    }
    out.extend(open.iter().map(|(_, planned)| to_seq(planned)));
    out
}

/// Reference best- or first-fit-decreasing over plain vectors.
fn naive_decreasing(docs: &[Vec<u32>], l: u32, fit: Fit) -> Vec<Sequence<usize>> {
    let mut items: Vec<Piece> = docs
        .iter()
        .enumerate()
        .flat_map(|(doc, d)| {
            pieces(d.len() as u32 + 1, NonZeroU32::new(l).unwrap())
                .map(move |range| Piece { doc, range })
        })
        .collect();
    items.sort_by_key(|p| {
        (
            std::cmp::Reverse(p.range.end - p.range.start),
            p.doc,
            p.range.start,
        )
    });
    let mut bins: Vec<(u32, Vec<Piece>)> = Vec::new();
    for piece in items {
        let len = piece.range.end - piece.range.start;
        let fits = bins
            .iter()
            .enumerate()
            .filter(|(_, (room, _))| *room >= len);
        let chosen = match fit {
            Fit::Best => fits
                .min_by_key(|(i, (room, _))| (*room, *i))
                .map(|(i, _)| i),
            Fit::First => fits.map(|(i, _)| i).next(),
        };
        let i = chosen.unwrap_or_else(|| {
            bins.push((l, Vec::new()));
            bins.len() - 1
        });
        bins[i].0 -= len;
        bins[i].1.push(piece);
    }
    bins.iter()
        .map(|(_, planned)| fill(planned, EOS, |i| (i, docs[i].as_slice())))
        .collect()
}

proptest! {
    #[test]
    fn packers_match_their_references(
        lens in proptest::collection::vec(0..40_u32, 0..40),
        l in 1..16_u32,
        k in 1..6_usize,
    ) {
        let docs = corpus(&lens);
        let total: u32 = lens.iter().map(|n| n + 1).sum();
        for strategy in [Strategy::BestFit(k), Strategy::Bfd, Strategy::Ffd, Strategy::Chunk] {
            let label = format!("{strategy:?} L={l} lens={lens:?}");
            let out = pack(&docs, l, strategy);
            assert_covers(&docs, l, &out, &label);
            prop_assert!(out.len() as u32 >= total.div_ceil(l), "{label}: below ⌈T/L⌉");
            match strategy {
                Strategy::BestFit(k) => {
                    assert_ding_cuts(&docs, l, &out, &label);
                    prop_assert_eq!(&out, &naive_best_fit(&docs, l, k), "{}", label);
                }
                Strategy::Bfd => {
                    assert_ding_cuts(&docs, l, &out, &label);
                    prop_assert_eq!(&out, &naive_decreasing(&docs, l, Fit::Best), "{}", label);
                }
                Strategy::Ffd => {
                    assert_ding_cuts(&docs, l, &out, &label);
                    prop_assert_eq!(&out, &naive_decreasing(&docs, l, Fit::First), "{}", label);
                }
                Strategy::Chunk => {
                    prop_assert_eq!(out.len() as u32, total.div_ceil(l), "{}", label);
                    let flat: Vec<u32> = out.iter().flat_map(|s| s.tokens.clone()).collect();
                    let expected: Vec<u32> = docs
                        .iter()
                        .flat_map(|d| d.iter().copied().chain([EOS]))
                        .collect();
                    prop_assert_eq!(flat, expected, "{}", label);
                }
            }
        }
    }
}
